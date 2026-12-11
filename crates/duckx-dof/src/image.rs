//! Small internal image container shared by the blurring stages.

/// A four-channel floating point image.
///
/// During processing the colour channels are premultiplied and the fourth
/// channel is coverage (alpha), usually in the `0..=1` range.
#[derive(Clone, Debug)]
pub(crate) struct Plane4 {
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) px: Vec<[f32; 4]>,
}

impl Plane4 {
    /// Allocates a fully transparent (all zero) plane.
    pub(crate) fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            px: vec![[0.0; 4]; w * h],
        }
    }

    /// True when the plane has no pixels.
    pub(crate) fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
}

#[cfg(test)]
mod tests {
    use super::Plane4;

    #[test]
    fn new_plane_is_zeroed() {
        let p = Plane4::new(3, 2);
        assert_eq!(p.px.len(), 6);
        assert!(!p.is_empty());
        assert!(p.px.iter().all(|v| *v == [0.0; 4]));
    }
}
