export const COMPUTER = "filepace://computer";
export const TAG_PREFIX = "filepace://tag/";
export const tagPath = (name: string) => TAG_PREFIX + encodeURIComponent(name);
export const virtual = (path?: string) => !!path?.startsWith("filepace://");
export function locationTitle(path: string) {
  if (path === "filepace://trash") return "回收站";
  if (path === COMPUTER)
    return navigator.platform.includes("Mac") ? "本机" : "此电脑";
  if (path.startsWith(TAG_PREFIX)) {
    try {
      return decodeURIComponent(path.slice(TAG_PREFIX.length));
    } catch {
      return "文件标签";
    }
  }
  return (
    path
      .replace(/[\\/]$/, "")
      .split(/[\\/]/)
      .pop() || path
  );
}
