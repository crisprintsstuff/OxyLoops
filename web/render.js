// Runs in a dedicated worker. Send the compiled module once and reuse the instance.
onmessage = ({ data }) => {
  if (data.module) {
    wasm_bindgen.initSync({ module: data.module });
    return;
  }
  const samples = wasm_bindgen.bar(data.bpm, data.swing, data.rows);
  postMessage({ samples, swing: data.swing }, [samples.buffer]);
};
