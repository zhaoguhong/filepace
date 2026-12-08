import { useEffect, useState } from "react";
import { call, desktop } from "./bridge";
import { basename } from "./model";
import {
  terminalLabels,
  type BuiltinTerminal,
  type TerminalChoice,
} from "./preferences";

export const windowsTerminalSettings =
  desktop && navigator.platform.startsWith("Win");

export function useInstalledTerminals(visible: boolean) {
  const [installed, setInstalled] = useState<BuiltinTerminal[]>();
  useEffect(() => {
    if (!windowsTerminalSettings || !visible) return;
    let active = true;
    call<BuiltinTerminal[]>("installed_terminals").then(
      (tools) => {
        if (active) setInstalled(tools);
      },
      () => {
        if (active) setInstalled(undefined);
      },
    );
    return () => {
      active = false;
    };
  }, [visible]);
  return installed;
}

export function terminalName(
  choice: TerminalChoice,
  installed?: BuiltinTerminal[],
) {
  if (typeof choice === "object") return basename(choice.custom);
  if (choice !== "auto") return terminalLabels[choice];
  if (installed?.includes("pwsh")) return terminalLabels.pwsh;
  if (installed?.includes("windowsPowerShell"))
    return terminalLabels.windowsPowerShell;
  return "PowerShell";
}

export default function TerminalSetting({
  choice,
  installed,
  change,
  test,
}: {
  choice: TerminalChoice;
  installed?: BuiltinTerminal[];
  change: (choice: TerminalChoice) => void;
  test?: () => void;
}) {
  const [error, setError] = useState("");
  const [choosing, setChoosing] = useState(false);
  const custom = typeof choice === "object" ? choice.custom : null;
  async function select(value: string) {
    setError("");
    if (value !== "choose") {
      change(value as "auto" | BuiltinTerminal);
      return;
    }
    setChoosing(true);
    try {
      const path = await call<string | null>("choose_terminal_program");
      if (path) change({ custom: path });
    } catch (error) {
      setError(String(error));
    } finally {
      setChoosing(false);
    }
  }
  return (
    <>
      <div className="setting-row terminal-setting">
        <span>
          <b>默认命令行工具</b>
          <small>
            {custom ||
              "自动选择时优先使用 PowerShell 7，找不到时使用 Windows PowerShell。"}
          </small>
        </span>
        <select
          aria-label="默认命令行工具"
          value={typeof choice === "object" ? "custom" : choice}
          disabled={choosing}
          onChange={(event) => void select(event.target.value)}
        >
          <option value="auto">自动选择 PowerShell</option>
          {Object.entries(terminalLabels).map(([key, label]) => {
            if (!installed?.includes(key as BuiltinTerminal) && key !== choice)
              return null;
            return (
              <option key={key} value={key}>
                {label}
                {installed && !installed.includes(key as BuiltinTerminal)
                  ? "（未找到）"
                  : ""}
              </option>
            );
          })}
          {custom && <option value="custom">{basename(custom)}</option>}
          <option value="choose">选择其他程序…</option>
        </select>
        <button
          className="storage-secondary"
          disabled={choosing || !test}
          onClick={test}
        >
          测试打开
        </button>
      </div>
      {error && (
        <p className="danger-text" role="alert">
          {error}
        </p>
      )}
    </>
  );
}
