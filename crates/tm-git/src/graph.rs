//! Lane layout for the commit graph view. Pure: commits come from `git log --topo-order` (newest first).
use serde::Serialize;

/// `(x1, y1, x2, y2, colour)`: x are lane columns; y is 0 (row top), 0.5 (the commit dot) or 1 (row bottom).
pub type Segment = (usize, f64, usize, f64, usize);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub hash: String,
    pub lane: usize,
    pub colour: usize,
    pub width: usize,
    pub segments: Vec<Segment>,
}

fn put(lanes: &mut Vec<Option<String>>, i: usize, v: Option<String>) {
    if i >= lanes.len() {
        lanes.resize(i + 1, None);
    }
    lanes[i] = v;
}

fn set_colour(colours: &mut Vec<usize>, i: usize, c: usize) {
    if i >= colours.len() {
        colours.resize(i + 1, 0);
    }
    colours[i] = c;
}

/// Lanes are columns; a lane keeps its column while it is open, so lines that pass a row go straight down.
/// `commits`: (hash, parents) pairs.
pub fn layout_graph<'a>(commits: impl IntoIterator<Item = (&'a str, &'a [String])>) -> Vec<Row> {
    let mut lanes: Vec<Option<String>> = Vec::new(); // the hash expected next in each column, None when free
    let mut colours: Vec<usize> = Vec::new();
    let mut next_colour = 0;
    let free = |lanes: &[Option<String>], except: Option<usize>| lanes.iter().enumerate().position(|(k, h)| h.is_none() && Some(k) != except).unwrap_or(lanes.len());
    let mut rows = Vec::new();
    for (hash, parents) in commits {
        let before = lanes.clone();
        let mut segments: Vec<Segment> = Vec::new();
        let lane = match before.iter().position(|h| h.as_deref() == Some(hash)) {
            Some(l) => l,
            None => {
                let l = free(&lanes, None);
                set_colour(&mut colours, l, next_colour);
                next_colour += 1;
                l
            }
        };
        for (i, h) in before.iter().enumerate() {
            if h.as_deref() == Some(hash) {
                segments.push((i, 0.0, lane, 0.5, colours[i])); // branches converging on this commit
                if i != lane {
                    lanes[i] = None;
                }
            }
        }
        put(&mut lanes, lane, parents.first().cloned());
        for p in parents.iter().skip(1) {
            let k = match lanes.iter().position(|h| h.as_deref() == Some(p.as_str())) {
                Some(k) => k,
                None => {
                    let k = free(&lanes, Some(lane));
                    put(&mut lanes, k, Some(p.clone()));
                    set_colour(&mut colours, k, next_colour);
                    next_colour += 1;
                    k
                }
            };
            segments.push((lane, 0.5, k, 1.0, colours[k]));
        }
        if !parents.is_empty() {
            segments.push((lane, 0.5, lane, 1.0, colours[lane]));
        }
        for (i, h) in before.iter().enumerate() {
            if h.is_some() && h.as_deref() != Some(hash) && lanes.get(i) == Some(h) {
                segments.push((i, 0.0, i, 1.0, colours[i]));
            }
        }
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }
        rows.push(Row { hash: hash.to_string(), lane, colour: colours[lane], width: before.len().max(lanes.len()).max(lane + 1), segments });
    }
    rows
}
