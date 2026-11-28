// SPDX-License-Identifier: AGPL-3.0-only
// Saving what a scene shows. The page does this itself, with the browser's
// own download, so it works wherever the artifact is opened.

/** Hands a `data:` or `blob:` URL to the browser as a download. */
export function download(url, name) {
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.style.display = "none";
  document.body.append(a);
  a.click();
  a.remove();
  if (url.startsWith("blob:")) setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

/**
 * Starts recording frames into a WebM. The scene calls `frame` with its
 * canvases after each draw; `stop` resolves to the file. `null` when the
 * browser has no recorder for WebM.
 * @param {number} width device pixels
 * @param {number} height
 * @param {number[]} ground the page color, behind everything
 */
export function recordLoop(width, height, ground) {
  if (typeof MediaRecorder === "undefined") return null;
  const mimeType = ["video/webm;codecs=vp9", "video/webm;codecs=vp8", "video/webm"].find((t) =>
    MediaRecorder.isTypeSupported(t),
  );
  if (!mimeType) return null;
  // Encoders want even sizes.
  const canvas = document.createElement("canvas");
  canvas.width = width - (width % 2);
  canvas.height = height - (height % 2);
  const ctx = canvas.getContext("2d");
  ctx.fillStyle = `rgb(${ground.map((v) => Math.round(v * 255)).join(" ")})`;
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  if (!canvas.captureStream) return null;
  const stream = canvas.captureStream();
  const recorder = new MediaRecorder(stream, { mimeType, videoBitsPerSecond: 10_000_000 });
  const chunks = [];
  recorder.ondataavailable = (e) => e.data.size && chunks.push(e.data);
  recorder.start();
  return {
    /** Lays the 3D picture and the text over it into the next video frame. */
    frame(...layers) {
      for (const layer of layers) ctx.drawImage(layer, 0, 0);
    },
    stop() {
      return new Promise((resolve) => {
        recorder.onstop = () => {
          stream.getTracks().forEach((t) => t.stop());
          resolve(new Blob(chunks, { type: "video/webm" }));
        };
        recorder.stop();
      });
    },
  };
}
