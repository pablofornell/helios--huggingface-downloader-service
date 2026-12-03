export interface HubFile {
  path: string;
  data: Uint8Array;
  lfs: boolean;
  sha256: string;
  blobId: string;
}
/** A model or a dataset. */
export interface HubModel {
  id: string;
  folder: string;
  commit: string;
  revisions: Record<string, string>;
  gated: false | 'auto' | 'manual';
  card: Record<string, unknown>;
  access: 'granted' | 'none' | 'pending' | 'rejected';
  asked: Record<string, unknown>[];
  files: HubFile[];
}
export interface HubFailures {
  api: number;
  resolve: number;
  cdn: number;
  drop: number;
  corrupt: boolean;
  match: string;
}
export interface HubRequest {
  origin: 'hub' | 'cdn';
  method: string;
  path: string;
  range: string | null;
  token: string | null;
}
export interface HubExtra {
  downloads?: number;
  likes?: number;
  tags?: string[];
  pipeline_tag?: string | null;
  library_name?: string | null;
  gated?: false | 'auto' | 'manual';
  card?: Record<string, unknown>;
  access?: HubModel['access'];
  private?: boolean;
  lastModified?: string;
  revisions?: Record<string, string>;
}
export interface Hub {
  base: string;
  cdnBase: string;
  models: Map<string, HubModel>;
  datasets: Map<string, HubModel>;
  renamed: Map<string, string>;
  speed: number | null;
  fail: HubFailures;
  users: Map<string, string>;
  log: HubRequest[];
  transfers: number;
  maxTransfers: number;
  add(id: string, files: Record<string, number | string>, extra?: HubExtra): HubModel;
  addDataset(id: string, files: Record<string, number | string>, extra?: HubExtra): HubModel;
  /** The authors change the model card: a new commit with the same files. */
  changeCard(model: HubModel, card: Record<string, unknown>): void;
  heal(): void;
  stop(): Promise<void>;
}
export function bytesFor(name: string, size: number): Uint8Array;
export function startHub(options: { port: number; cdnPort: number }): Promise<Hub>;
