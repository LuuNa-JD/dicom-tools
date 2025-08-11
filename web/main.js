import init, { mpr_axial_mid } from "../crates/wasm_bindings/pkg/wasm_bindings.js";

const $ = (s) => document.querySelector(s);
await init(); // charge wasm

$("#go").onclick = async () => {
  const files = Array.from($("#files").files || []);
  if (files.length === 0) { $("#status").textContent = "Choisis un dossier de DICOM."; return; }

  $("#status").textContent = `Lecture ${files.length} fichiers...`;
  const names = [];
  const blobs = [];
  for (const f of files) {
    names.push(f.name);
    const buf = await f.arrayBuffer();
    blobs.push(new Uint8Array(buf));
  }

  const wc = parseFloat($("#wc").value || "40");
  const ww = parseFloat($("#ww").value || "400");

  $("#status").textContent = "Construction volume + MPR (Wasm)...";
  const img = mpr_axial_mid(names, blobs, wc, ww);

  const canvas = $("#c");
  canvas.width = img.width;
  canvas.height = img.height;
  const ctx = canvas.getContext("2d");
  const imageData = ctx.createImageData(img.width, img.height);
  // grayscale → RGBA
  for (let i = 0, j = 0; i < img.data.length; i++, j += 4) {
    const v = img.data[i];
    imageData.data[j] = v;
    imageData.data[j + 1] = v;
    imageData.data[j + 2] = v;
    imageData.data[j + 3] = 255;
  }
  ctx.putImageData(imageData, 0, 0);
  $("#status").textContent = `OK (${img.width}×${img.height})`;
};
