import { useEffect, useState, type FormEvent } from "react";

type Project = { id: string; name: string };
type BoqItem = {
  id: string;
  project_id: string;
  code: string;
  description: string;
  unit: string;
};
type CostRow = {
  boq_item_id: string;
  code: string;
  description: string;
  unit: string;
  quantity_delta: number | null;
  quantity_uncertainty: number | null;
  rate_minor_units: number | null;
  rate_effective_from: string | null;
  rate_source: string | null;
  cost_delta_minor_units: number | null;
  cost_uncertainty_minor_units: number | null;
  status: string;
};
type CostResult = {
  previous_takeoff_id: string;
  current_takeoff_id: string;
  currency: string;
  as_of_date: string;
  rows: CostRow[];
  caveat: string;
};

const API_BASE_URL = (import.meta.env.VITE_API_BASE_URL?.trim() ?? "").replace(/\/$/, "");
const UNITS = ["mm", "cm", "m", "in", "ft", "mm2", "cm2", "m2", "in2", "ft2"];

async function api<T>(path: string, apiKey: string, init?: RequestInit): Promise<T> {
  const response = await fetch(`${API_BASE_URL}${path}`, {
    ...init,
    headers: {
      ...(init?.body ? { "content-type": "application/json" } : {}),
      Authorization: `Bearer ${apiKey}`,
      ...init?.headers,
    },
  });
  const payload = await response.json().catch(() => ({}));
  if (!response.ok) {
    const message =
      payload && typeof payload === "object" && "error" in payload
        ? String(payload.error)
        : `Request failed (${response.status}).`;
    throw new Error(message);
  }
  return payload as T;
}

function today(): string {
  const date = new Date();
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

function formatMinor(value: number | null, currency: string): string {
  if (value === null) return "Not calculated";
  return `${currency} ${value.toLocaleString()} minor units`;
}

export default function BoqWorkspace({ apiKey }: { apiKey: string }) {
  const [projects, setProjects] = useState<Project[]>([]);
  const [projectId, setProjectId] = useState("");
  const [projectName, setProjectName] = useState("");
  const [items, setItems] = useState<BoqItem[]>([]);
  const [code, setCode] = useState("");
  const [description, setDescription] = useState("");
  const [unit, setUnit] = useState("m");
  const [rateItemId, setRateItemId] = useState("");
  const [currency, setCurrency] = useState("USD");
  const [rateMinor, setRateMinor] = useState("0");
  const [effectiveFrom, setEffectiveFrom] = useState(today());
  const [rateSource, setRateSource] = useState("");
  const [previousTakeoffId, setPreviousTakeoffId] = useState("");
  const [currentTakeoffId, setCurrentTakeoffId] = useState("");
  const [asOfDate, setAsOfDate] = useState(today());
  const [result, setResult] = useState<CostResult | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  async function refreshProjects() {
    const rows = await api<Project[]>("/api/v1/projects", apiKey);
    setProjects(rows);
    if (!projectId && rows.length) setProjectId(rows[0].id);
  }

  async function refreshItems(id: string) {
    const rows = await api<BoqItem[]>(`/api/v1/projects/${id}/boq-items`, apiKey);
    setItems(rows);
    setRateItemId((current) => rows.some((item) => item.id === current) ? current : rows[0]?.id ?? "");
  }

  useEffect(() => {
    if (!apiKey.trim()) {
      setProjects([]);
      setProjectId("");
      setItems([]);
      setError("");
      return;
    }
    void refreshProjects().catch((cause: unknown) => {
      setError(cause instanceof Error ? cause.message : "Could not load projects.");
    });
  }, [apiKey]);

  useEffect(() => {
    if (!apiKey.trim() || !projectId) {
      setItems([]);
      return;
    }
    void refreshItems(projectId).catch((cause: unknown) => {
      setError(cause instanceof Error ? cause.message : "Could not load BOQ items.");
    });
  }, [projectId, apiKey]);

  async function submitProject(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    setNotice("");
    try {
      const created = await api<Project>("/api/v1/projects", apiKey, {
        method: "POST",
        body: JSON.stringify({ name: projectName }),
      });
      setProjectName("");
      await refreshProjects();
      setProjectId(created.id);
      setNotice(`Project “${created.name}” created.`);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Project creation failed.");
    } finally {
      setBusy(false);
    }
  }

  async function submitItem(event: FormEvent) {
    event.preventDefault();
    if (!projectId) return;
    setBusy(true);
    setError("");
    setNotice("");
    try {
      const created = await api<BoqItem>(`/api/v1/projects/${projectId}/boq-items`, apiKey, {
        method: "POST",
        body: JSON.stringify({ code, description, unit }),
      });
      setCode("");
      setDescription("");
      await refreshItems(projectId);
      setRateItemId(created.id);
      setNotice(`BOQ item ${created.code} created.`);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "BOQ item creation failed.");
    } finally {
      setBusy(false);
    }
  }

  async function submitRate(event: FormEvent) {
    event.preventDefault();
    if (!projectId || !rateItemId) return;
    const parsedRate = Number(rateMinor);
    if (!Number.isSafeInteger(parsedRate) || parsedRate < 0) {
      setError("Enter a non-negative whole number of minor currency units.");
      return;
    }
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await api(
        `/api/v1/projects/${projectId}/boq-items/${rateItemId}/rates`,
        apiKey,
        {
          method: "POST",
          body: JSON.stringify({
            currency: currency.trim().toUpperCase(),
            rate_minor_units: parsedRate,
            effective_from: effectiveFrom,
            source: rateSource,
          }),
        },
      );
      setNotice("Rate schedule entry saved.");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Rate creation failed.");
    } finally {
      setBusy(false);
    }
  }

  async function calculateCost(event: FormEvent) {
    event.preventDefault();
    setBusy(true);
    setError("");
    setNotice("");
    setResult(null);
    try {
      const calculated = await api<CostResult>("/api/v1/cost-impact", apiKey, {
        method: "POST",
        body: JSON.stringify({
          previous_takeoff_id: previousTakeoffId.trim(),
          current_takeoff_id: currentTakeoffId.trim(),
          currency: currency.trim().toUpperCase(),
          as_of_date: asOfDate,
        }),
      });
      setResult(calculated);
      setNotice("Cost impact calculated from the saved takeoffs and applicable explicit rates.");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Cost impact calculation failed.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="workspace boq-workspace" aria-labelledby="boq-heading">
      {!apiKey.trim() && <p className="comparison-empty">Enter your organization API key in the header to access project data.</p>}
      <div className="section-heading">
        <div>
          <div className="step-label">QUANTITIES AND COST</div>
          <h2 id="boq-heading">BOQ and cost impact</h2>
        </div>
        <span className="file-limit">EXPLICIT RATES ONLY</span>
      </div>

      {error && <p className="feedback error" role="alert">{error}</p>}
      {notice && <p className="boq-notice" role="status">{notice}</p>}

      <div className="boq-grid">
        <form className="boq-panel" onSubmit={submitProject}>
          <h3>Project</h3>
          <label>
            Active project
            <select value={projectId} onChange={(event) => setProjectId(event.target.value)}>
              <option value="">Select a project</option>
              {projects.map((project) => (
                <option key={project.id} value={project.id}>{project.name}</option>
              ))}
            </select>
          </label>
          <label>
            New project name
            <input value={projectName} onChange={(event) => setProjectName(event.target.value)} maxLength={200} required />
          </label>
          <button className="secondary-button" disabled={busy || !apiKey.trim()}>Create project</button>
        </form>

        <form className="boq-panel" onSubmit={submitItem}>
          <h3>BOQ item</h3>
          <label>
            Item code
            <input value={code} onChange={(event) => setCode(event.target.value)} maxLength={64} required disabled={!projectId} />
          </label>
          <label>
            Description
            <input value={description} onChange={(event) => setDescription(event.target.value)} maxLength={500} required disabled={!projectId} />
          </label>
          <label>
            Unit
            <select value={unit} onChange={(event) => setUnit(event.target.value)} disabled={!projectId}>
              {UNITS.map((value) => <option key={value}>{value}</option>)}
            </select>
          </label>
          <button className="secondary-button" disabled={busy || !projectId}>Add BOQ item</button>
        </form>
      </div>

      <div className="boq-panel boq-items-panel">
        <h3>Project BOQ register</h3>
        {!projectId ? (
          <p className="comparison-empty">Create or select a project to view its BOQ.</p>
        ) : items.length === 0 ? (
          <p className="comparison-empty">No BOQ items have been added to this project.</p>
        ) : (
          <div className="boq-table-wrap">
            <table className="boq-table">
              <thead><tr><th>Code</th><th>Description</th><th>Unit</th></tr></thead>
              <tbody>
                {items.map((item) => (
                  <tr key={item.id}><td>{item.code}</td><td>{item.description}</td><td>{item.unit}</td></tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>

      <div className="boq-grid">
        <form className="boq-panel" onSubmit={submitRate}>
          <h3>Effective-dated rate</h3>
          <label>
            BOQ item
            <select value={rateItemId} onChange={(event) => setRateItemId(event.target.value)} required disabled={!items.length}>
              {items.map((item) => <option key={item.id} value={item.id}>{item.code} · {item.unit}</option>)}
            </select>
          </label>
          <div className="boq-inline-fields">
            <label>Currency<input value={currency} onChange={(event) => setCurrency(event.target.value.toUpperCase().slice(0, 3))} maxLength={3} required /></label>
            <label>Rate in minor units<input type="number" min="0" step="1" value={rateMinor} onChange={(event) => setRateMinor(event.target.value)} required /></label>
          </div>
          <label>Effective from<input type="date" value={effectiveFrom} onChange={(event) => setEffectiveFrom(event.target.value)} required /></label>
          <label>Rate source / reference<input value={rateSource} onChange={(event) => setRateSource(event.target.value)} maxLength={500} required /></label>
          <button className="secondary-button" disabled={busy || !rateItemId}>Save rate</button>
          <p className="boq-help">Rates are not inferred. Enter the rate in minor currency units per one BOQ unit.</p>
        </form>

        <form className="boq-panel" onSubmit={calculateCost}>
          <h3>Revision cost impact</h3>
          <label>Previous takeoff ID<input value={previousTakeoffId} onChange={(event) => setPreviousTakeoffId(event.target.value)} required placeholder="Takeoff UUID" /></label>
          <label>Current takeoff ID<input value={currentTakeoffId} onChange={(event) => setCurrentTakeoffId(event.target.value)} required placeholder="Takeoff UUID" /></label>
          <div className="boq-inline-fields">
            <label>Currency<input value={currency} onChange={(event) => setCurrency(event.target.value.toUpperCase().slice(0, 3))} maxLength={3} required /></label>
            <label>As-of date<input type="date" value={asOfDate} onChange={(event) => setAsOfDate(event.target.value)} required /></label>
          </div>
          <button className="primary-button" disabled={busy}>Calculate cost impact</button>
          <p className="boq-help">Takeoffs must belong to successive revisions of the same drawing.</p>
        </form>
      </div>

      {result && (
        <div className="boq-panel boq-result">
          <h3>Indicative cost impact · {result.currency}</h3>
          <p className="boq-help">As of {result.as_of_date}. Values below are in minor currency units.</p>
          <div className="boq-table-wrap">
            <table className="boq-table">
              <thead><tr><th>BOQ item</th><th>Quantity delta</th><th>Rate</th><th>Cost delta</th><th>Cost uncertainty</th><th>Status</th></tr></thead>
              <tbody>
                {result.rows.map((row) => (
                  <tr key={row.boq_item_id}>
                    <td><strong>{row.code}</strong><small>{row.description} · {row.unit}</small></td>
                    <td>{row.quantity_delta === null ? "—" : row.quantity_delta.toLocaleString()} {row.unit}</td>
                    <td>{row.rate_minor_units === null ? "—" : row.rate_minor_units.toLocaleString()}</td>
                    <td>{formatMinor(row.cost_delta_minor_units, result.currency)}</td>
                    <td>{formatMinor(row.cost_uncertainty_minor_units, result.currency)}</td>
                    <td>{row.status.replaceAll("_", " ")}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <p className="comparison-caveat">{result.caveat}</p>
        </div>
      )}
    </section>
  );
}
