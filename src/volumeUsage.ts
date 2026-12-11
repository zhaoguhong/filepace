import { isMac } from "./fileDrag";
import { formatSize } from "./model";
import type { StorageVolume } from "./storageTypes";

export function volumeUsage(volume?: StorageVolume) {
  if (
    !volume ||
    volume.total === null ||
    volume.total <= 0 ||
    volume.available === null
  )
    return null;

  const unit = isMac ? 1000 : 1024;
  return {
    percent: Math.round(
      ((volume.total - volume.available) / volume.total) * 100,
    ),
    available: formatSize(volume.available, unit),
    total: formatSize(volume.total, unit),
  };
}
