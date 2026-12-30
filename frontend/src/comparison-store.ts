export type ReviewStatus = "pending" | "confirmed" | "rejected";

export type ComparisonSession<T> = {
  id: string;
  savedAt: number;
  title: string;
  comparison: T;
  reviewStatuses: Record<string, ReviewStatus>;
};

const DATABASE_NAME = "plandelta-comparisons";
const STORE_NAME = "sessions";
let databasePromise: Promise<IDBDatabase> | undefined;

function openDatabase(): Promise<IDBDatabase> {
  if (typeof indexedDB === "undefined") {
    return Promise.reject(new Error("Saved comparison sessions require browser storage."));
  }
  if (!databasePromise) {
    databasePromise = new Promise((resolve, reject) => {
      const request = indexedDB.open(DATABASE_NAME, 1);
      request.onupgradeneeded = () => {
        const database = request.result;
        if (!database.objectStoreNames.contains(STORE_NAME)) {
          database.createObjectStore(STORE_NAME, { keyPath: "id" });
        }
      };
      request.onsuccess = () => {
        request.result.onversionchange = () => {
          request.result.close();
          databasePromise = undefined;
        };
        resolve(request.result);
      };
      request.onerror = () => {
        databasePromise = undefined;
        reject(request.error ?? new Error("Could not open comparison storage."));
      };
    });
  }
  return databasePromise;
}

async function requestResult<T>(mode: IDBTransactionMode, run: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const database = await openDatabase();
  return new Promise((resolve, reject) => {
    const transaction = database.transaction(STORE_NAME, mode);
    const request = run(transaction.objectStore(STORE_NAME));
    let result!: T;
    request.onsuccess = () => {
      result = request.result;
    };
    request.onerror = () => reject(request.error ?? new Error("Comparison storage request failed."));
    transaction.oncomplete = () => resolve(result);
    transaction.onerror = () => reject(transaction.error ?? new Error("Comparison storage transaction failed."));
    transaction.onabort = () => reject(transaction.error ?? new Error("Comparison storage transaction failed."));
  });
}

export async function saveComparisonSession<T>(session: ComparisonSession<T>): Promise<void> {
  await requestResult("readwrite", (store) => store.put(session));
}

export async function listComparisonSessions<T>(): Promise<ComparisonSession<T>[]> {
  const sessions = await requestResult<ComparisonSession<T>[]>("readonly", (store) => store.getAll());
  return sessions.sort((a, b) => b.savedAt - a.savedAt);
}

export async function loadComparisonSession<T>(id: string): Promise<ComparisonSession<T> | undefined> {
  return requestResult("readonly", (store) => store.get(id));
}

export async function deleteComparisonSession(id: string): Promise<void> {
  await requestResult("readwrite", (store) => store.delete(id));
}
