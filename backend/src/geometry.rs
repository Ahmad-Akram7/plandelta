use lopdf::{content::Operation, Document, Object};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct GeometryDocument { pub page_count: usize, pub pages: Vec<GeometryPage> }
#[derive(Debug, Serialize)]
pub struct GeometryPage {
    pub page_number: u32,
    pub media_box: [f64; 4],
    pub crop_box: [f64; 4],
    pub rotation_degrees: i64,
    pub width: f64,
    pub height: f64,
    pub coordinate_system: &'static str,
    pub paths: Vec<VectorPath>,
}
#[derive(Debug, Serialize)]
pub struct VectorPath { pub segments: Vec<PathSegment>, pub paint_operator: String }
#[derive(Debug, Serialize)]
#[serde(tag="type", rename_all="snake_case")]
pub enum PathSegment {
    MoveTo { x:f64, y:f64 }, LineTo { x:f64, y:f64 },
    CurveTo { x1:f64,y1:f64,x2:f64,y2:f64,x3:f64,y3:f64 }, Close
}
#[derive(Clone,Copy)]
struct Matrix([f64;6]);
impl Matrix {
    const ID:Self=Self([1.,0.,0.,1.,0.,0.]);
    fn point(self,x:f64,y:f64)->(f64,f64){let [a,b,c,d,e,f]=self.0;(a*x+c*y+e,b*x+d*y+f)}
    fn concat(self,r:Self)->Self {let [a,b,c,d,e,f]=self.0;let [g,h,i,j,k,l]=r.0;Self([a*g+c*h,b*g+d*h,a*i+c*j,b*i+d*j,a*k+c*l+e,b*k+d*l+f])}
}
pub fn extract(bytes:&[u8])->Result<GeometryDocument,String>{
 let doc=Document::load_mem(bytes).map_err(|_|"PDF parsing failed".to_owned())?;
 let pages=doc.get_pages(); if pages.is_empty(){return Err("PDF contains no pages".into())}
 if pages.len()>500{return Err("PDF exceeds the 500-page limit".into())}
 let mut out=Vec::new();let mut count=0usize;
 for (n,id) in pages {
  let mb = page_box(&doc, id, b"MediaBox")?;
  let cb = page_box(&doc, id, b"CropBox").unwrap_or(mb);
  let rot = inherited(&doc, id, b"Rotate").ok().and_then(|v| num(&v)).unwrap_or(0.0) as i64;
  let normalized_rotation = rot.rem_euclid(360);
  if ![0, 90, 180, 270].contains(&normalized_rotation) {
      return Err(format!("page {n} has unsupported rotation {rot}; expected a multiple of 90 degrees"));
  }
  let page_matrix = page_space_matrix(cb, normalized_rotation);
  let width = if normalized_rotation % 180 == 0 { cb[2] - cb[0] } else { cb[3] - cb[1] };
  let height = if normalized_rotation % 180 == 0 { cb[3] - cb[1] } else { cb[2] - cb[0] };
  if width <= 0.0 || height <= 0.0 {
      return Err(format!("page {n} has invalid CropBox dimensions"));
  }
  let content=doc.get_and_decode_page_content(id).map_err(|_|format!("could not decode page {n} content"))?;
  count+=content.operations.len();if count>100_000{return Err("PDF exceeds the 100000-operator limit".into())}
  let mut extracted = paths(&content.operations)?;
  for path in &mut extracted {
      for segment in &mut path.segments { transform_segment(segment, page_matrix); }
  }
  out.push(GeometryPage {
      page_number: n, media_box: mb, crop_box: cb,
      rotation_degrees: normalized_rotation, width, height,
      coordinate_system: "crop_box_top_left_points",
      paths: extracted,
  });
 }
 Ok(GeometryDocument{page_count:out.len(),pages:out})
}
fn paths(ops:&[Operation])->Result<Vec<VectorPath>,String>{
 let(mut m,mut stack,mut cur,mut out)=(Matrix::ID,Vec::new(),Vec::new(),Vec::new());
 for op in ops {
  let v:Vec<f64>=op.operands.iter().map(num).collect::<Option<_>>().unwrap_or_default();
  match op.operator.as_str(){
   "q"=>stack.push(m),"Q"=>m=stack.pop().ok_or("unbalanced graphics state")?,
   "cm" if v.len()==6=>m=m.concat(Matrix([v[0],v[1],v[2],v[3],v[4],v[5]])),
   "m" if v.len()==2=>{let(x,y)=m.point(v[0],v[1]);cur.push(PathSegment::MoveTo{x,y})},
   "l" if v.len()==2=>{let(x,y)=m.point(v[0],v[1]);cur.push(PathSegment::LineTo{x,y})},
   "c" if v.len()==6=>{let(x1,y1)=m.point(v[0],v[1]);let(x2,y2)=m.point(v[2],v[3]);let(x3,y3)=m.point(v[4],v[5]);cur.push(PathSegment::CurveTo{x1,y1,x2,y2,x3,y3})},
   "re" if v.len()==4=>{let(x,y)=m.point(v[0],v[1]);cur.push(PathSegment::MoveTo{x,y});for (x,y) in [(v[0]+v[2],v[1]),(v[0]+v[2],v[1]+v[3]),(v[0],v[1]+v[3])] {let(x,y)=m.point(x,y);cur.push(PathSegment::LineTo{x,y})}cur.push(PathSegment::Close)},
   "h"=>cur.push(PathSegment::Close),
   "S"|"s"|"f"|"F"|"f*"|"B"|"B*"|"b"|"b*"=>if !cur.is_empty(){if matches!(op.operator.as_str(),"s"|"b"|"b*"){cur.push(PathSegment::Close)}out.push(VectorPath{segments:std::mem::take(&mut cur),paint_operator:op.operator.clone()})},
   "n"=>cur.clear(),_=>{}
  }
 }
 Ok(out)
}
fn inherited(doc:&Document,id:(u32,u16),key:&[u8])->lopdf::Result<Object>{
 let mut current=id;for _ in 0..32{let d=doc.get_dictionary(current)?;if let Ok(v)=d.get_deref(key,doc){return Ok(v.clone())}current=d.get(b"Parent")?.as_reference()?}Err(lopdf::Error::ObjectNotFound)
}
fn page_box(doc: &Document, id: (u32, u16), key: &[u8]) -> Result<[f64; 4], String> {
 let label = String::from_utf8_lossy(key);
 let o = inherited(doc, id, key).map_err(|_| format!("missing {label}"))?;
 let a = match o {
  Object::Array(a) if a.len() == 4 => a,
  _ => return Err(format!("invalid {label}")),
 };
 let v: Vec<f64> = a.iter().map(num).collect::<Option<_>>().ok_or_else(|| format!("invalid {label}"))?;
 if v.iter().any(|x| !x.is_finite()) || v[2] <= v[0] || v[3] <= v[1] {
  return Err(format!("invalid {label} bounds"));
 }
 Ok([v[0], v[1], v[2], v[3]])
}
fn page_space_matrix(b: [f64; 4], rotation: i64) -> Matrix {
 let [llx, lly, urx, ury] = b;
 match rotation {
  0 => Matrix([1.0, 0.0, 0.0, -1.0, -llx, ury]),
  90 => Matrix([0.0, 1.0, 1.0, 0.0, -lly, -llx]),
  180 => Matrix([-1.0, 0.0, 0.0, 1.0, urx, -lly]),
  270 => Matrix([0.0, -1.0, -1.0, 0.0, ury, urx]),
  _ => unreachable!("rotation is validated before use"),
 }
}
fn transform_segment(segment: &mut PathSegment, matrix: Matrix) {
 match segment {
  PathSegment::MoveTo { x, y } | PathSegment::LineTo { x, y } => (*x, *y) = matrix.point(*x, *y),
  PathSegment::CurveTo { x1, y1, x2, y2, x3, y3 } => {
   (*x1, *y1) = matrix.point(*x1, *y1);
   (*x2, *y2) = matrix.point(*x2, *y2);
   (*x3, *y3) = matrix.point(*x3, *y3);
  }
  PathSegment::Close => {}
 }
}
fn num(o:&Object)->Option<f64>{match o{Object::Integer(v)=>Some(*v as f64),Object::Real(v)=>Some(f64::from(*v)),_=>None}}
#[cfg(test)]
mod tests{
 use super::*;use lopdf::{content::Content,dictionary,Stream};
 fn sample(ops:Vec<Operation>)->Vec<u8>{let mut d=Document::with_version("1.7");let ps=d.new_object_id();let c=d.add_object(Stream::new(dictionary!{},Content{operations:ops}.encode().unwrap()));let p=d.add_object(dictionary!{"Type"=>"Page","Parent"=>ps,"MediaBox"=>vec![0.into(),0.into(),200.into(),100.into()],"Contents"=>c});d.objects.insert(ps,Object::Dictionary(dictionary!{"Type"=>"Pages","Kids"=>vec![p.into()],"Count"=>1}));let root=d.add_object(dictionary!{"Type"=>"Catalog","Pages"=>ps});d.trailer.set("Root",root);let mut b=Vec::new();d.save_to(&mut b).unwrap();b}
 #[test]fn transforms_path_points(){let g=extract(&sample(vec![Operation::new("cm",vec![2.into(),0.into(),0.into(),2.into(),10.into(),5.into()]),Operation::new("m",vec![1.into(),2.into()]),Operation::new("l",vec![3.into(),4.into()]),Operation::new("S",vec![])])).unwrap();assert!(matches!(g.pages[0].paths[0].segments[0],PathSegment::MoveTo{x:12.,y:9.}));assert!(matches!(g.pages[0].paths[0].segments[1],PathSegment::LineTo{x:16.,y:13.}));}
 #[test]fn expands_rectangles(){let g=extract(&sample(vec![Operation::new("re",vec![1.into(),2.into(),3.into(),4.into()]),Operation::new("f",vec![])])).unwrap();assert_eq!(g.pages[0].paths[0].segments.len(),5);}
}
 #[test]
 fn crop_box_top_left_origin_is_normalized() {
  let matrix = page_space_matrix([10.0, 20.0, 210.0, 120.0], 0);
  assert_eq!(matrix.point(10.0, 120.0), (0.0, 0.0));
  assert_eq!(matrix.point(210.0, 20.0), (200.0, 100.0));
 }
 #[test]
 fn rotations_map_crop_box_corners_to_positive_page_space() {
  let b = [10.0, 20.0, 210.0, 120.0];
  assert_eq!(page_space_matrix(b, 90).point(10.0, 20.0), (0.0, 0.0));
  assert_eq!(page_space_matrix(b, 90).point(210.0, 120.0), (100.0, 200.0));
  assert_eq!(page_space_matrix(b, 180).point(210.0, 20.0), (0.0, 0.0));
  assert_eq!(page_space_matrix(b, 270).point(210.0, 120.0), (0.0, 0.0));
 }

