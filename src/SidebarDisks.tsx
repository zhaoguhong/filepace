import { useEffect, useState } from "react";
import {
  ChevronDown,
  ChevronRight,
  Eject,
  HardDrive,
  Laptop,
  Network,
  Unplug,
} from "lucide-react";
import { isMac } from "./fileDrag";
import { COMPUTER } from "./specialLocations";
import { call, desktop } from "./bridge";
import type { Place } from "./model";
import type { StorageVolume } from "./storageTypes";
import { volumeUsage } from "./volumeUsage";

export default function SidebarDisks({
  places,
  currentPath,
  onBrowse,
  onError,
}: {
  places: Place[];
  currentPath: string;
  onBrowse: (path: string) => void;
  onError: (message: string) => void;
}) {
  const [computer, setComputer] = useState(isMac ? "本机" : "此电脑");
  const [expanded, expand] = useState(
    () => localStorage.getItem("filepace-drives-collapsed") !== "yes",
  );
  const [busy, setBusy] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    void call<string>("computer_name")
      .then((name) => {
        if (active && name) setComputer(name);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);
  const [volumes, setVolumes] = useState<StorageVolume[] | null>(null);
  const [hint, setHint] = useState<{
    path: string;
    left: number;
    top: number;
  } | null>(null);

  useEffect(() => {
    let disposed = false;
    let reading = false;
    async function refresh() {
      if (reading || document.hidden) return;
      reading = true;
      try {
        const next = await call<StorageVolume[]>("storage_volumes");
        if (!disposed) setVolumes(next);
      } catch {
        if (!disposed) setVolumes(null);
      } finally {
        reading = false;
      }
    }
    void refresh();
    const timer = window.setInterval(refresh, 60_000);
    window.addEventListener("filepace-volumes", refresh);
    window.addEventListener("focus", refresh);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      disposed = true;
      window.clearInterval(timer);
      window.removeEventListener("filepace-volumes", refresh);
      window.removeEventListener("focus", refresh);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, []);

  useEffect(() => {
    if (!hint) return;
    const hide = () => setHint(null);
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") hide();
    };
    window.addEventListener("keydown", escape);
    window.addEventListener("scroll", hide, true);
    window.addEventListener("resize", hide);
    return () => {
      window.removeEventListener("keydown", escape);
      window.removeEventListener("scroll", hide, true);
      window.removeEventListener("resize", hide);
    };
  }, [hint]);

  function show(path: string, button: HTMLButtonElement) {
    const rect = button.getBoundingClientRect();
    setHint({ path, left: rect.right + 8, top: rect.top + rect.height / 2 });
  }

  const disks = volumes ?? places.filter((place) => place.kind === "disk");
  return (
    <>
      <div className="section-label section-spaced">位置</div>
      <div className="device-row">
        <button
          className={`place ${currentPath === COMPUTER ? "selected" : ""}`}
          onClick={() => onBrowse(COMPUTER)}
        >
          <Laptop size={16} />
          <span>{computer}</span>
        </button>
        <button
          className="device-action"
          aria-label="展开驱动器"
          aria-expanded={expanded}
          onClick={() => {
            localStorage.setItem(
              "filepace-drives-collapsed",
              expanded ? "yes" : "no",
            );
            expand(!expanded);
          }}
        >
          {expanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
        </button>
      </div>
      {expanded &&
        disks
          .filter((d) => !isMac || d.path !== "/")
          .map((disk) => {
            const usage = volumeUsage("total" in disk ? disk : undefined);
            const capacity = usage
              ? `已用 ${usage.percent}% · 可用 ${usage.available} · 总容量 ${usage.total}`
              : "容量暂不可用";
            const details = capacity + " · " + disk.path;
            const action = "action" in disk ? disk.action : null;
            const showing = hint?.path === disk.path;
            return (
              <div className="device-row" key={disk.path}>
                <button
                  className={`place sidebar-disk ${disk.path === currentPath ? "selected" : ""}`}
                  aria-description={details}
                  onMouseEnter={(event) => show(disk.path, event.currentTarget)}
                  onMouseLeave={(event) => {
                    if (!event.currentTarget.matches(":focus-visible"))
                      setHint(null);
                  }}
                  onFocus={(event) => {
                    if (event.currentTarget.matches(":focus-visible"))
                      show(disk.path, event.currentTarget);
                  }}
                  onBlur={() => setHint(null)}
                  onClick={() => onBrowse(disk.path)}
                >
                  <span className="sidebar-disk-name">
                    <HardDrive size={15} />
                    {disk.name}
                  </span>
                  {usage && (
                    <span className="sidebar-disk-track" aria-hidden="true">
                      <span style={{ width: `${usage.percent}%` }} />
                    </span>
                  )}
                </button>
                {action && (
                  <button
                    className="device-action"
                    title={action === "disconnect" ? "断开连接" : "推出"}
                    aria-label={`${action === "disconnect" ? "断开连接" : "推出"} ${disk.name} (${disk.path})`}
                    disabled={!desktop || busy !== null}
                    onClick={async () => {
                      setBusy(disk.path);
                      try {
                        await call("volume_action", {
                          path: disk.path,
                          action,
                        });
                        window.dispatchEvent(new Event("filepace-volumes"));
                      } catch (e) {
                        onError(String(e));
                      } finally {
                        setBusy(null);
                      }
                    }}
                  >
                    {action === "disconnect" ? (
                      <Unplug size={13} />
                    ) : (
                      <Eject size={13} />
                    )}
                  </button>
                )}
                {showing && (
                  <div
                    className="sidebar-disk-hint"
                    role="tooltip"
                    style={{ left: hint.left, top: hint.top }}
                  >
                    {details}
                  </div>
                )}
              </div>
            );
          })}
      <button
        className="place"
        disabled={!desktop}
        onClick={() =>
          void call("open_network").catch((e) => onError(String(e)))
        }
      >
        <Network size={16} />
        网络
      </button>
    </>
  );
}
