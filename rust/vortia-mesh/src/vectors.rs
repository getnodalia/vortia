//! The arithmetic of plain `[f64; 3]` points, which surfaces and body meshes are kept in.

type Point = [f64; 3];

pub fn sub([ax, ay, az]: Point, [bx, by, bz]: Point) -> Point {
    [ax - bx, ay - by, az - bz]
}

pub fn add([ax, ay, az]: Point, [bx, by, bz]: Point) -> Point {
    [ax + bx, ay + by, az + bz]
}

pub fn scale(a: Point, by: f64) -> Point {
    a.map(|component| component * by)
}

pub fn dot([ax, ay, az]: Point, [bx, by, bz]: Point) -> f64 {
    ax * bx + ay * by + az * bz
}

/// Twice the area of the triangle `a`, `b` and the origin make, along its right-hand normal.
pub fn cross([ax, ay, az]: Point, [bx, by, bz]: Point) -> Point {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

pub fn norm(a: Point) -> f64 {
    dot(a, a).sqrt()
}
