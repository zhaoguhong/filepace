import { useEffect, useState } from "react";
import { ArrowLeft, ArrowRight, HardDrive, RefreshCw } from "lucide-react";
import { call } from "./bridge";
import type { Entry } from "./model";
import FileIcon from "./FileIcon";
import { COMPUTER, locationTitle } from "./specialLocations";
import type { StorageVolume } from "./storageTypes";
import { volumeUsage } from "./volumeUsage";

export default function LocationResults({
  path,
  back,
  forward,
  browse,
  open,
  edit,
}: {
  path: string;
  back?: () => void;
  forward?: () => void;
  browse: (path: string) => void;
  open: (entry: Entry) => void;
  edit: (path: string) => void;
}) {
  const computer = path === COMPUTER;
  const [volumes, setVolumes] = useState<StorageVolume[]>([]);
  const [files, setFiles] = useState<Entry[]>([]);
  const [loading, setLoading] = useState(true);
  const [warning, setWarning] = useState("");
  const [error, setError] = useState("");
  const [revision, refresh] = useState(0);
  useEffect(() => {
    const update = () => refresh((v) => v + 1);
    window.addEventListener("focus", update);
    window.addEventListener(
      computer ? "filepace-volumes" : "filepace-tags",
      update,
    );
    return () => {
      window.removeEventListener("focus", update);
      window.removeEventListener(
        computer ? "filepace-volumes" : "filepace-tags",
        update,
      );
    };
  }, [computer]);
  useEffect(() => {
    let active = true;
    setError("");
    setWarning("");
    setLoading(true);
    const read = computer
      ? call<StorageVolume[]>("storage_volumes").then(
          (v) => active && setVolumes(v ?? []),
        )
      : call<{ entries: Entry[]; warning?: string }>("tagged_files", {
          name: locationTitle(path),
        }).then((v) => {
          if (active) {
            setFiles(v?.entries ?? []);
            setWarning(v?.warning ?? "");
          }
        });
    read
      .catch((e) => active && setError(String(e)))
      .finally(() => active && setLoading(false));
    return () => {
      active = false;
    };
  }, [path, computer, revision]);
  return (
    <section
      className="location-results"
      aria-label={computer ? "本机驱动器" : "标签结果"}
    >
      <header>
        <button aria-label="后退" disabled={!back} onClick={back}>
          <ArrowLeft size={16} />
        </button>
        <button aria-label="前进" disabled={!forward} onClick={forward}>
          <ArrowRight size={16} />
        </button>
        <h3>{locationTitle(path)}</h3>
        <button aria-label="刷新位置" onClick={() => refresh((v) => v + 1)}>
          <RefreshCw size={15} />
        </button>
      </header>
      {warning && <p role="status">{warning}</p>}
      {error ? (
        <p role="alert">{error}</p>
      ) : loading ? (
        <p role="status">正在读取…</p>
      ) : computer ? (
        volumes.map((v) => {
          const u = volumeUsage(v);
          return (
            <button
              className="location-result"
              key={v.path}
              onClick={() => browse(v.path)}
            >
              <HardDrive size={19} />
              <span>
                <b>{v.name}</b>
                <small>{v.path}</small>
                {u && (
                  <span className="drive-meter">
                    <i style={{ width: `${u.percent}%` }} />
                  </span>
                )}
              </span>
              {u && (
                <small>
                  {u.available} 可用 · 共 {u.total}
                </small>
              )}
            </button>
          );
        })
      ) : files.length ? (
        files.map((e) => (
          <div className="tag-result" key={e.path}>
            <button
              className="location-result"
              onClick={() => open(e)}
              onContextMenu={(event) => {
                event.preventDefault();
                edit(e.path);
              }}
            >
              <FileIcon entry={e} />
              <span>
                <b>{e.name}</b>
                <small>{e.path}</small>
              </span>
            </button>
            <button
              aria-label={`编辑 ${e.name} 的标签`}
              onClick={() => edit(e.path)}
            >
              标签…
            </button>
          </div>
        ))
      ) : (
        <p>没有找到带此标签的项目</p>
      )}
    </section>
  );
}
