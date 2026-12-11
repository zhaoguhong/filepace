export type StorageVolume = {
  action?: "eject" | "disconnect" | null;
  name: string;
  path: string;
  total: number | null;
  available: number | null;
};
export type ScanCounts = {
  files: number;
  folders: number;
  bytes: number;
  allocatedBytes?: number;
  skipped: number;
};
export type RankedItem = {
  path: string;
  name: string;
  parent: string;
  size: number;
  files: number;
};
export type Category = { files: number; bytes: number; largest: RankedItem[] };
export type StorageTreeNode = RankedItem & {
  isDir: boolean;
  modified: number;
};
export type StorageReport = {
  path: string;
  counts: ScanCounts;
  categories: Record<string, Category>;
  folders: RankedItem[];
  tree?: StorageTreeNode[];
  treeComplete?: boolean;
};
export type StorageSnapshot = {
  scope: string;
  id: string;
  report: StorageReport;
};
