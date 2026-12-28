/** Night or day, and the grain of the paper that goes with it. */

const TILE = 256;
const STRENGTH = 0.036;

/** One tile of fine specks. The same numbers every time, so the paper never changes. */
function grain(day: boolean): string {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = TILE;
  const ctx = canvas.getContext("2d")!; // a fresh canvas always has one
  const image = ctx.createImageData(TILE, TILE);
  let seed = 7;
  const random = () => { // mulberry32, from -1 to 1
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 2 ** 31 - 1;
  };
  for (let i = 0; i < image.data.length; i += 4) {
    const speck = ((random() + random()) / 2) * STRENGTH;
    const light = speck > 0;
    image.data.fill(light ? 255 : 0, i, i + 3);
    image.data[i + 3] = Math.min(255, Math.abs(speck) * (light ? 255 : day ? 125 : 510));
  }
  ctx.putImageData(image, 0, 0);
  return canvas.toDataURL();
}

export function setLight(light: "night" | "day"): void {
  const root = document.documentElement;
  root.classList.toggle("day", light === "day");
  root.style.setProperty("--grain", `url(${grain(light === "day")})`);
  // one speck is one dot of the screen, also on a sharp one
  root.style.setProperty("--grain-size", `${TILE / devicePixelRatio}px`);
}
