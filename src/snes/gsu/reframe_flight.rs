//! Transient observation for the checksum-bound Star Fox flight profile.
const PIXELS: usize = 224 * 192;
#[derive(Default)]
pub struct FlightPage {
    pub generation: u32,
    pub spans: Vec<[u32; 3]>,
    pub winners: Vec<u8>,
}
#[derive(Default)]
pub(super) struct FlightObserver {
    pages: [FlightPage; 2],
    pending: FlightPage,
    staged: Option<(usize, FlightPage)>,
    synced: bool,
    overflow: bool,
    serial: u32,
}
impl FlightObserver {
    pub(super) fn plot(&mut self, r: &[u16; 16], bank: u8, col: u8, por: u8, scbr: u8, scmr: u8) {
        let (x, y) = (usize::from(r[1] as u8), usize::from(r[2] as u8));
        if !self.synced
            || x >= 224
            || y >= 192
            || scbr != 11
            || scmr & 0x25 != 0x21
            || por & 0x10 != 0
        {
            return;
        }
        let pair = if por & 2 != 0 { col } else { (col & 15) * 17 };
        // Only the two PLOT sites in this ROM's fixed-point span filler
        // expose R7/R9 edges and R8/R10 signed slopes. Every other PLOT
        // remains native, including shadows, particles and textured pixels.
        let polygon = bank == 1
            && matches!(r[15], 0xa75c | 0xa75e)
            && r[7] <= r[9]
            && r[7] >> 8 <= r[1]
            && r[1] <= r[9] >> 8;
        let nibble = if (x ^ y) & 1 == 0 {
            pair & 15
        } else {
            pair >> 4
        };
        self.pending.winners[y * 224 + x] = if polygon { nibble + 1 } else { 255 };
        if polygon && x == usize::from(r[7] >> 8) {
            if self.pending.spans.len() >= 8192 {
                self.overflow = true;
                return;
            }
            self.pending.spans.push([
                u32::from(r[7]) | (u32::from(r[9]) << 16),
                u32::from(r[8]) | (u32::from(r[10]) << 16),
                (y as u32) | (u32::from(pair) << 8),
            ]);
        }
    }
    pub(super) fn upload(&mut self, src: u32, dst: u16, count: u16) {
        // Both 10.5 KiB transfers must target consecutive halves of the
        // same inactive VRAM page. Ignore a partial first capture after load.
        if count != 0x2a00 {
            if matches!(dst, 0 | 0x1500 | 0x3000 | 0x4500) {
                self.pages[usize::from(dst >= 0x3000)] = FlightPage::default();
                self.staged = None;
                self.synced = false;
            }
            return;
        }
        if src == 0x702c00 && matches!(dst, 0 | 0x3000) {
            let old = std::mem::replace(
                &mut self.pending,
                FlightPage {
                    winners: vec![0; PIXELS],
                    ..Default::default()
                },
            );
            let page = usize::from(dst != 0);
            self.pages[page] = FlightPage::default();
            self.staged = (self.synced && !self.overflow).then_some((page, old));
            self.synced = true;
            self.overflow = false;
        } else if src == 0x705600 && matches!(dst, 0x1500 | 0x4500) {
            let page = usize::from(dst == 0x4500);
            self.pages[page] = FlightPage::default();
            if let Some((first, mut data)) = self.staged.take()
                && first == page
            {
                self.serial = self.serial.wrapping_add(1).max(1);
                data.generation = self.serial;
                self.pages[page] = data;
            }
        }
    }
    pub(super) fn page(&self, page: usize) -> Option<&FlightPage> {
        self.pages.get(page).filter(|p| p.generation != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_requires_a_synced_pair_of_completed_transfers() {
        let mut f = FlightObserver::default();
        let first = |f: &mut FlightObserver, page: u16| f.upload(0x702c00, page, 0x2a00);
        let second = |f: &mut FlightObserver, page: u16| f.upload(0x705600, page + 0x1500, 0x2a00);
        first(&mut f, 0);
        second(&mut f, 0);
        assert!(f.page(0).is_none());
        first(&mut f, 0x3000);
        second(&mut f, 0x3000);
        assert_eq!(f.page(1).unwrap().generation, 1);
        first(&mut f, 0);
        second(&mut f, 0x3000);
        assert!(f.page(0).is_none() && f.page(1).is_none());
        first(&mut f, 0);
        f.upload(0x705600, 0x1500, 0);
        assert!(f.page(0).is_none());
    }
}
