import { useEffect, useState } from "react";
import { ChevronDown, ChevronRight, Pin, Tags as TagsIcon } from "lucide-react";
import ModalDialog from "./ModalDialog";
import { call, desktop } from "./bridge";
import { watchTags, type Tags, type TagItem } from "./tagReads";
import { tagPath } from "./specialLocations";

const colors = [
  "#92959c",
  "#858991",
  "#56a747",
  "#9b6bc5",
  "#4f91d5",
  "#d8b23d",
  "#dc665f",
  "#e69549",
];
const labels = ["无色", "灰色", "绿色", "紫色", "蓝色", "黄色", "红色", "橙色"];
export function TagDot({ color }: { color: number }) {
  return (
    <i
      className="tag-dot"
      aria-hidden="true"
      style={{ backgroundColor: colors[color] ?? colors[0] }}
    />
  );
}
export function FileTagDots({ path }: { path: string }) {
  const [value, setValue] = useState<Tags>({});
  useEffect(() => watchTags(path, setValue), [path]);
  const names = Object.keys(value);
  return names.length ? (
    <span
      className="file-tag-dots"
      title={names.join("、")}
      aria-label={names.join("、")}
    >
      {names.slice(0, 3).map((name) => (
        <TagDot key={name} color={value[name]} />
      ))}
    </span>
  ) : null;
}
const pinsKey = "filepace-pinned-tags-v1";
function getPins(): Tags {
  try {
    return JSON.parse(localStorage.getItem(pinsKey) ?? "{}") ?? {};
  } catch {
    return {};
  }
}
export function TagSidebar({
  path,
  go,
  manage,
}: {
  path: string;
  go: (path: string) => void;
  manage: () => void;
}) {
  const [pins, setPins] = useState(getPins);
  const [expanded, expand] = useState(true);
  useEffect(() => {
    const read = () => setPins(getPins());
    window.addEventListener("storage", read);
    window.addEventListener("filepace-pins", read);
    return () => {
      window.removeEventListener("storage", read);
      window.removeEventListener("filepace-pins", read);
    };
  }, []);
  return (
    <section className="sidebar-group" aria-label="文件标签">
      <div className="section-label sidebar-group-label section-spaced">
        <button
          className="sidebar-disclosure"
          aria-expanded={expanded}
          onClick={() => expand(!expanded)}
        >
          {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          标签
        </button>
        <button title="管理固定标签" aria-label="管理固定标签" onClick={manage}>
          <Pin size={14} />
        </button>
      </div>
      {expanded &&
        Object.entries(pins).map(([name, color]) => (
          <button
            key={name}
            className={`place ${path === tagPath(name) ? "selected" : ""}`}
            onClick={() => go(tagPath(name))}
          >
            <TagDot color={color} />
            <span>{name}</span>
          </button>
        ))}
    </section>
  );
}
export function TagEditor({
  paths,
  onClose,
  onChange,
}: {
  paths: string[];
  onClose: () => void;
  onChange: () => void;
}) {
  const editing = paths.length > 0;
  const [names, setNames] = useState<Tags>({});
  const [items, setItems] = useState<Record<string, TagItem>>({});
  const [changes, change] = useState<Record<string, boolean>>({});
  const [pins, setPins] = useState(getPins);
  const [name, setName] = useState("");
  const [color, setColor] = useState(0);
  const [working, setWorking] = useState(true);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    Promise.all([
      call<Tags>("tag_catalog"),
      editing
        ? call<Record<string, TagItem>>("read_tags", { paths, editing: true })
        : Promise.resolve({} as Record<string, TagItem>),
    ])
      .then(([catalog, values]) => {
        if (!active) return;
        const all = { ...getPins(), ...catalog };
        for (const item of Object.values(values ?? {}))
          for (const [key, c] of Object.entries(item.tags))
            if (c || !Object.hasOwn(all, key)) all[key] = c;
        setNames(all);
        setItems(values ?? {});
        setReady(true);
      })
      .catch((e) => active && setError(String(e)))
      .finally(() => active && setWorking(false));
    return () => {
      active = false;
    };
  }, [paths, editing]);
  function pin(tag: string, c: number) {
    const next = { ...getPins() };
    if (Object.hasOwn(next, tag)) delete next[tag];
    else
      Object.defineProperty(next, tag, {
        value: c,
        enumerable: true,
        configurable: true,
        writable: true,
      });
    localStorage.setItem(pinsKey, JSON.stringify(next));
    setPins(next);
    window.dispatchEvent(new Event("filepace-pins"));
  }
  function create() {
    const tag = name.trim();
    if (!tag) return;
    if (tag.length > 255 || /[\u0000-\u001f]/.test(tag)) {
      setError("请输入有效的标签名");
      return;
    }
    const c = Object.hasOwn(names, tag) ? names[tag] : color;
    setNames({ ...names, [tag]: c });
    if (editing) change({ ...changes, [tag]: true });
    else if (!Object.hasOwn(pins, tag)) pin(tag, c);
    setName("");
  }
  async function save() {
    const add = Object.fromEntries(
      Object.entries(changes)
        .filter(([, on]) => on)
        .map(([tag]) => [tag, names[tag]]),
    );
    const remove = Object.keys(changes).filter((k) => !changes[k]);
    setWorking(true);
    setError("");
    try {
      const expected = Object.fromEntries(
        Object.entries(items).map(([path, item]) => [path, item.identity]),
      );
      const errors = await call<string[]>("edit_tags", {
        paths,
        add,
        remove,
        expected,
      });
      onChange();
      if (errors?.length) setError(errors.join("\n"));
      else onClose();
    } catch (e) {
      setError(String(e));
    } finally {
      setWorking(false);
    }
  }
  return (
    <ModalDialog
      label={editing ? "编辑文件标签" : "管理固定标签"}
      className="form-modal tag-editor"
      onEscape={() => !working && onClose()}
    >
      <h3>
        <TagsIcon size={17} />{" "}
        {editing ? `编辑标签 · ${paths.length} 项` : "固定到侧边栏"}
      </h3>
      {Object.values(items).some((i) => i.local) && (
        <p>部分项目使用本地标签，仅在本机 Filepace 可见。</p>
      )}
      <div className="tag-choices">
        {Object.entries(names)
          .sort(([a], [b]) => a.localeCompare(b))
          .map(([tag, c]) => {
            const count = Object.values(items).filter((i) =>
              Object.hasOwn(i.tags, tag),
            ).length;
            const checked = Object.hasOwn(changes, tag)
              ? changes[tag]
              : count === paths.length;
            return (
              <div key={tag}>
                <label>
                  {editing && (
                    <input
                      type="checkbox"
                      checked={checked}
                      ref={(input) => {
                        if (input)
                          input.indeterminate =
                            !Object.hasOwn(changes, tag) &&
                            count > 0 &&
                            count < paths.length;
                      }}
                      onChange={() => change({ ...changes, [tag]: !checked })}
                    />
                  )}
                  <TagDot color={c} />
                  {tag}
                </label>
                <button
                  title={Object.hasOwn(pins, tag) ? "取消固定" : "固定到侧边栏"}
                  aria-label={`固定 ${tag}`}
                  aria-pressed={Object.hasOwn(pins, tag)}
                  onClick={() => pin(tag, c)}
                >
                  <Pin size={15} />
                </button>
              </div>
            );
          })}
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          create();
        }}
      >
        <input
          aria-label="新标签名称"
          maxLength={255}
          placeholder="新标签名称"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <select
          aria-label="标签颜色"
          value={color}
          onChange={(e) => setColor(Number(e.target.value))}
        >
          {labels.map((v, i) => (
            <option key={i} value={i}>
              {v}
            </option>
          ))}
        </select>
        <button disabled={!ready || !name.trim()}>
          {editing ? "添加" : "固定"}
        </button>
      </form>
      {working && (
        <p role="status">{ready ? "正在保存标签…" : "正在读取标签…"}</p>
      )}
      {error && <p role="alert">{error}</p>}
      <div className="dialog-actions">
        <button onClick={onClose} disabled={working && ready}>
          {editing ? "取消" : "完成"}
        </button>
        {editing && (
          <button
            className="primary"
            disabled={
              working || !ready || !desktop || !Object.keys(changes).length
            }
            onClick={save}
          >
            保存标签
          </button>
        )}
      </div>
    </ModalDialog>
  );
}
