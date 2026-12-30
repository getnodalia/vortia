//! Which cells each face joins, and the cells cut into ranges that threads can work on.
//!
//! A sum over faces into the cells either side of them is the loop a finite-volume code spends
//! its time in, and two threads must not add to one cell. So the cells are cut into ranges of
//! [`BLOCK`], and each range knows the faces that touch it: a thread adds to its own cells only,
//! and visits a face between two ranges from both. The cut depends on the mesh alone, never on
//! the threads, and each cell adds its faces in ascending order, the order one loop over all the
//! faces adds them in: the result is the same bit for bit.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use crate::polymesh::{PatchKind, PolyMesh};

/// Cells in a range.
pub const BLOCK: usize = 2048;

/// A range of cells and the faces that touch it.
#[derive(Debug, Clone, PartialEq)]
pub struct CellBlock {
    pub cells: Range<usize>,
    /// The internal faces its cells own.
    pub faces: Range<usize>,
    /// The internal faces its cells are the neighbour of whose owner is in an earlier range,
    /// ascending. All of them come before `faces`.
    pub incoming: Vec<usize>,
    /// The boundary faces of its cells, ascending: `(face, cell)` as in
    /// [`Addressing::boundary`].
    pub boundary: Vec<(usize, usize)>,
}

/// The two cells of every internal face.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Addressing {
    owner: Vec<usize>,
    neighbour: Vec<usize>,
    boundary: Vec<(usize, usize)>,
    /// Where the faces each cell owns start, and the end of the last one's.
    own_start: Vec<usize>,
    /// The faces each cell is the neighbour of, cell after cell and ascending in each.
    nb_start: Vec<usize>,
    nb_faces: Vec<usize>,
    blocks: Vec<CellBlock>,
}

impl Addressing {
    /// For `n` cells, the internal faces between `owner` and `neighbour`, and `(face, cell)` of
    /// each boundary face that carries something, ascending, counted from the first one.
    ///
    /// Faces out of order (owners ascending, and below their neighbours) or that name a cell that
    /// is not there leave [`blocks`](Self::blocks) empty: the cells cannot be cut.
    pub fn new(
        n: usize,
        owner: Vec<usize>,
        neighbour: Vec<usize>,
        boundary: Vec<(usize, usize)>,
    ) -> Self {
        let mut a = Self {
            owner,
            neighbour,
            boundary,
            ..Self::default()
        };
        if a.is_ordered(n) && a.boundary.iter().all(|&(_, c)| c < n) {
            a.cut(n);
        }
        a
    }

    fn is_ordered(&self, n: usize) -> bool {
        let mut previous = 0;
        self.owner.len() == self.neighbour.len()
            && self.owner.iter().zip(&self.neighbour).all(|(&o, &nb)| {
                let ok = previous <= o && o < nb && nb < n;
                previous = o;
                ok
            })
    }

    fn cut(&mut self, n: usize) {
        let starts = |cells: &[usize]| {
            let mut s = vec![0usize; n + 1];
            for &c in cells {
                if let Some(x) = s.get_mut(c + 1) {
                    *x += 1;
                }
            }
            let mut total = 0;
            for x in &mut s {
                total += *x;
                *x = total;
            }
            s
        };
        self.own_start = starts(&self.owner);
        self.nb_start = starts(&self.neighbour);
        let mut next = self.nb_start.clone();
        self.nb_faces = vec![0; self.neighbour.len()];
        for (f, &c) in self.neighbour.iter().enumerate() {
            if let Some(at) = next.get_mut(c) {
                if let Some(x) = self.nb_faces.get_mut(*at) {
                    *x = f;
                }
                *at += 1;
            }
        }
        let start_of = |c: usize| self.own_start.get(c).copied().unwrap_or(0);
        self.blocks = (0..n.div_ceil(BLOCK))
            .map(|b| {
                let cells = b * BLOCK..((b + 1) * BLOCK).min(n);
                CellBlock {
                    faces: start_of(cells.start)..start_of(cells.end),
                    cells,
                    incoming: Vec::new(),
                    boundary: Vec::new(),
                }
            })
            .collect();
        for (f, (&o, &nb)) in self.owner.iter().zip(&self.neighbour).enumerate() {
            if o / BLOCK != nb / BLOCK
                && let Some(b) = self.blocks.get_mut(nb / BLOCK)
            {
                b.incoming.push(f);
            }
        }
        for &(k, c) in &self.boundary {
            if let Some(b) = self.blocks.get_mut(c / BLOCK) {
                b.boundary.push((k, c));
            }
        }
    }

    /// The owner of each internal face.
    pub fn owner(&self) -> &[usize] {
        &self.owner
    }

    /// The neighbour of each internal face.
    pub fn neighbour(&self) -> &[usize] {
        &self.neighbour
    }

    /// The boundary faces that carry something (all but those of empty patches), counted from the
    /// first boundary face of the mesh, and the cell behind each.
    pub fn boundary(&self) -> &[(usize, usize)] {
        &self.boundary
    }

    /// The boundary faces up to the last that carries something. A list of what they carry need be
    /// no longer: the front and back of a plane case, which come last, are twice its cells.
    pub fn edges(&self) -> usize {
        self.boundary.last().map_or(0, |&(k, _)| k + 1)
    }

    /// The ranges of cells, in order; none when the faces are not in upper-triangular order.
    pub fn blocks(&self) -> &[CellBlock] {
        &self.blocks
    }

    /// The faces cell `c` owns. Nothing when the faces are out of order.
    pub fn owned(&self, c: usize) -> Range<usize> {
        let from = self.own_start.get(c).copied().unwrap_or(0);
        from..self.own_start.get(c + 1).copied().unwrap_or(from)
    }

    /// Where the faces of each of `cells` start, and the end of the last one's: they are owned one
    /// after the other. Nothing when the faces are out of order.
    pub fn starts(&self, cells: &Range<usize>) -> &[usize] {
        self.own_start
            .get(cells.start..cells.end + 1)
            .unwrap_or_default()
    }

    /// The faces cell `c` is the neighbour of, ascending. Nothing when the faces are out of order.
    pub fn neighboured(&self, c: usize) -> &[usize] {
        let from = self.nb_start.get(c).copied().unwrap_or(0);
        let to = self.nb_start.get(c + 1).copied().unwrap_or(from);
        self.nb_faces.get(from..to).unwrap_or_default()
    }
}

/// The addressing of a mesh, made when it is first asked for. Two meshes are equal whether or
/// not it has been.
#[derive(Debug, Clone, Default)]
pub(crate) struct Lazy(OnceLock<Arc<Addressing>>);

impl PartialEq for Lazy {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Lazy {
    pub(crate) fn of(&self, mesh: &PolyMesh) -> &Arc<Addressing> {
        self.0.get_or_init(|| {
            let (inner, outer) = mesh
                .owner()
                .split_at_checked(mesh.n_internal_faces())
                .unwrap_or_default();
            let live = mesh
                .patches()
                .iter()
                .flat_map(|p| std::iter::repeat_n(p.kind != PatchKind::Empty, p.size));
            let boundary = outer
                .iter()
                .copied()
                .enumerate()
                .zip(live)
                .filter_map(|(face, live)| live.then_some(face))
                .collect();
            Arc::new(Addressing::new(
                mesh.n_cells(),
                inner.to_vec(),
                mesh.neighbour().to_vec(),
                boundary,
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip of `w` by `h` cells: the faces of each, right then up.
    fn strip(w: usize, h: usize) -> Addressing {
        let (mut l, mut u) = (Vec::new(), Vec::new());
        for c in 0..w * h {
            if c % w + 1 < w {
                l.push(c);
                u.push(c + 1);
            }
            if c + w < w * h {
                l.push(c);
                u.push(c + w);
            }
        }
        let boundary = (0..w).chain((0..w * h).step_by(w)).enumerate().collect();
        Addressing::new(w * h, l, u, boundary)
    }

    #[test]
    fn each_cell_meets_its_faces_once_and_in_order() {
        let a = strip(60, 100);
        assert_eq!(a.blocks().len(), 6000_usize.div_ceil(BLOCK));
        let mut met = vec![Vec::new(); 6000];
        for b in a.blocks() {
            for &f in &b.incoming {
                met[a.neighbour()[f]].push(f);
            }
            for f in b.faces.clone() {
                met[a.owner()[f]].push(f);
                if b.cells.contains(&a.neighbour()[f]) {
                    met[a.neighbour()[f]].push(f);
                }
            }
        }
        for (c, faces) in met.iter().enumerate() {
            let mut all = a.neighboured(c).to_vec();
            all.extend(a.owned(c));
            assert_eq!(*faces, all, "cell {c}");
            assert!(faces.is_sorted());
        }
        let edges: usize = a.blocks().iter().map(|b| b.boundary.len()).sum();
        assert_eq!(edges, 160);
        assert_eq!(a.edges(), 160);
        assert_eq!(a.starts(&(2..5)), [4, 6, 8, 10]);
    }

    #[test]
    fn the_edges_end_at_the_last_live_one() {
        let of = |boundary| Addressing::new(3, vec![0, 1], vec![1, 2], boundary).edges();
        assert_eq!(of(Vec::new()), 0);
        assert_eq!(of(vec![(0, 2), (4, 1)]), 5);
    }

    #[test]
    fn faces_out_of_order_are_not_cut() {
        for (n, l, u) in [
            (3, vec![1, 0], vec![2, 1]),
            (3, vec![1], vec![0]),
            (3, vec![0], vec![3]),
            (3, vec![0, 1], vec![1]),
        ] {
            assert!(Addressing::new(n, l, u, Vec::new()).blocks().is_empty());
        }
        assert!(
            Addressing::new(3, vec![0], vec![1], vec![(0, 3)])
                .blocks()
                .is_empty()
        );
        let good = Addressing::new(3, vec![0, 1], vec![1, 2], vec![(0, 2)]);
        assert_eq!(good.blocks().len(), 1);
    }
}
