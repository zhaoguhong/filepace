const button = document.querySelector("#export");
const message = document.querySelector("#status");
button.onclick = async () => {
  button.disabled = true;
  try {
    const entries = {};
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i);
      if (key?.startsWith("filepace-")) entries[key] = localStorage.getItem(key);
    }
    const file = await window.__TAURI__.core.invoke("export_settings", {entries});
    message.textContent = "导出完成。备份文件保存在 " + file;
  } catch (error) {
    message.textContent = String(error);
    button.disabled = false;
  }
};
