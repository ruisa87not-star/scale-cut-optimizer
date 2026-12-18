async function call(command, args) {
  try {
    return await window.__TAURI__.core.invoke(command, args);
  } catch (error) {
    throw new Error(String(error));
  }
}

window.cuttingOptimizer = {
  optimise: request => call('optimise', { request }),
  saveWorkbook: bytes => call('save_workbook', new Uint8Array(bytes)),
};
