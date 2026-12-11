// Lane layout for the commit graph view. Pure: commits come from `git log --topo-order` (newest first).

/**
 * commits: [{hash, parents}] -> rows [{hash, lane, width, segments:[[x1, y1, x2, y2, colour]]}]
 * Lanes are columns; y is 0 (row top), 0.5 (the commit dot) or 1 (row bottom). A lane keeps its column
 * while it is open, so lines that pass a row go straight down.
 */
export function layoutGraph(commits) {
  const lanes = []; // lanes[i] = hash expected next in column i, or null when free
  const colours = []; let nextColour = 0;
  const free = (except = -1) => { const i = lanes.findIndex((h, k) => h == null && k !== except); return i < 0 ? lanes.length : i; };
  const rows = [];
  for (const c of commits) {
    const before = lanes.slice(); const segments = [];
    let lane = before.indexOf(c.hash);
    if (lane < 0) { lane = free(); colours[lane] = nextColour++; }
    for (let i = 0; i < before.length; i++) {
      if (before[i] == null) continue;
      if (before[i] === c.hash) { segments.push([i, 0, lane, 0.5, colours[i]]); if (i !== lane) lanes[i] = null; } // branches converging on this commit
    }
    const [first, ...others] = c.parents;
    lanes[lane] = first ?? null;
    for (const p of others) {
      let k = lanes.indexOf(p);
      if (k < 0) { k = free(lane); lanes[k] = p; colours[k] = nextColour++; }
      segments.push([lane, 0.5, k, 1, colours[k]]);
    }
    if (first) segments.push([lane, 0.5, lane, 1, colours[lane]]);
    for (let i = 0; i < before.length; i++) if (before[i] != null && before[i] !== c.hash && lanes[i] === before[i]) segments.push([i, 0, i, 1, colours[i]]);
    while (lanes.length && lanes[lanes.length - 1] == null) lanes.pop();
    rows.push({ hash: c.hash, lane, colour: colours[lane], width: Math.max(before.length, lanes.length, lane + 1), segments });
  }
  return rows;
}
