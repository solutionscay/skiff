use crate::theme::Tokens;

impl Tokens {
    /// Group colors follow list order and keep contrast on the current surfaces.
    pub(super) fn group_ink(&self, index: usize) -> u32 {
        const COLORS: [u32; 6] = [0x9ec1ff, 0xf28fd0, 0x7ee0cb, 0xe0c07e, 0xff9e7a, 0xc3e88d];
        self.ink(COLORS[index % COLORS.len()])
    }
}
