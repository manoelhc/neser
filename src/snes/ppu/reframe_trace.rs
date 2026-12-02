//! Observational SNES Mode 0/1 OBJ trace for Reframe16. Not part of save state.

use super::{Ppu, SCREEN_HEIGHT, SCREEN_WIDTH, background::PixelSource};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ObjProvenance {
    pub oam_index: u8,
    /// 15-bit VRAM word address at which the fetched 4bpp tile starts.
    pub tile_word: u16,
    /// Fine tile coordinates after flips.
    pub tile_x: u8,
    pub tile_y: u8,
    pub color_index: u8,
    pub palette: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObjTracePixel {
    pub x: u16,
    pub y: u16,
    pub source: ObjProvenance,
    /// The BGR555 value the normal OBJ render path already read from CGRAM.
    pub cgram_color: u16,
    /// Winning main OBJ with full brightness and no native clip.
    /// A nonreplaceable winner is evidence of its palette value only.
    pub replaceable: bool,
    /// Exact observed operand/operator/effective-half tuple from native composition.
    pub transfer: u32,
}

/// The four bitplane bytes read by the existing OBJ sliver decoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObjChrRow {
    pub screen_y: u16,
    pub oam_index: u8,
    pub tile_word: u16,
    pub tile_y: u8,
    pub palette: u8,
    pub planes: [u8; 4],
    /// Geometry from the same attribute-fetch path; never re-read OAM.
    pub source_x: u8,
    pub source_y: u8,
    pub width: u8,
    pub height: u8,
    pub origin_x: i16,
    pub origin_y: u8,
    pub hflip: bool,
    pub vflip: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObjTraceFrame {
    /// Display mode held throughout the captured frame.
    pub bg_mode: u8,
    /// Opaque main-screen OBJ winners only; absence is the coverage mask.
    pub visible_obj: Vec<ObjTracePixel>,
    /// Bounded row evidence, empty if active-display memory mutations make it ambiguous.
    pub chr_rows: Vec<ObjChrRow>,
    pub chr_stable: bool,
    /// Interleaved [world-coordinate proof, raw BGR555 << 17 | native transfer].
    pub scenery: Vec<u32>,
    pub scenery_ui_dots: u32,
    pub scenery_obj_dots: u32,
    pub scenery_unstable: bool,
}

#[derive(Debug, Default, Clone)]
pub(super) struct ObjTraceWork {
    pixels: Vec<ObjTracePixel>,
    dots: usize,
    bg_mode: Option<u8>,
    chr_rows: Vec<ObjChrRow>,
    chr_ambiguous: bool,
    unsupported: bool,
    pub(super) per_pixel: bool,
    pub(super) capture_obj: bool,
    pub(super) scenery: bool,
    pub(super) full_scene: bool,
    pub(super) flight:bool,
    pub(super) country: bool,
    pub(super) routines: bool,
    pub(super) letter_cell: std::cell::Cell<u32>,
    pub(super) bg_word: std::cell::Cell<u32>,
    pub(super) scene_sub_safe: std::cell::Cell<bool>,
    scene_words: Vec<u32>,
    scene_ui_dots: u32,
    scene_obj_dots: u32,
    scene_unstable: bool,
}

impl Ppu {
    pub(crate) fn flight_vmadd(&self)->u16{self.vram_address}
    pub(crate) fn flight_palette(&self)->[u16;16]{
        std::array::from_fn(|i|{let n=(112+i)*2;u16::from_le_bytes([self.cgram[n],self.cgram[n+1]])&0x7fff})
    }
    pub(crate) fn set_flight_trace(&mut self){
        self.set_reframe_trace(false,true,true);
        if let Some(w)=&mut self.reframe_work{w.flight=true;w.full_scene=true;}
    }
    fn capture_flight_dot(&mut self,x:usize,y:usize,source:PixelSource,color:u16,unclipped:bool,transfer:u32){
        use super::background::{ScreenTarget,WindowLayer};
        let mut word=0;
        let mut under=color;
        let valid=self.bg_mode==2 && !self.use_high_res_output && self.setini==0 && self.inidisp&0x8f==15
            && unclipped && transfer==0 && self.bg_tilemap_base[0]==0x2c00 && self.bg_char_base[1]==0x5000
            && matches!(self.bg_char_base[0],0|0x3000)
            && (16..240).contains(&x) && (28..176).contains(&y)
            && self.tm&1!=0 && !self.bg_tile_size_16[0] && !self.mosaic_bg_enabled(0)
            && !self.layer_disabled_by_window(ScreenTarget::Main,WindowLayer::Bg(0),x as u16,y as u16)
            && self.effective_offsets(0,x as u16,y as u16)==(x as u16,(y+1) as u16)
            && self.read_bg_map_entry(0,(x/8) as u16,((y+1)/8) as u16)
                == 0x1c00+((x/8-2)*24+(y+1)/8-2) as u16;
        if valid{
            let proof=self.reframe_work.as_ref().unwrap().bg_word.get();
            let kind=match source{PixelSource::Bg(0)=>1,PixelSource::Bg(1)=>2,PixelSource::Backdrop=>3,_=>0};
            if kind!=0{
                word=1|(kind<<1)|(u32::from(self.bg_char_base[0]!=0)<<3)|((proof>>1&1023)<<4)|((proof>>11&1023)<<14);
                if kind==1{
                    // Recover the native surface uncovered by a fractional polygon edge.
                    // The extra passive resolve must not change the CGRAM access latch.
                    let cursor=self.cgram_render_index.get();
                    under=self.resolve_screen_layers(ScreenTarget::Main,x as u16,y as u16,true).color;
                    self.cgram_render_index.set(cursor);
                }
            }
        }
        let w=self.reframe_work.as_mut().unwrap();
        w.unsupported|=w.dots!=y*SCREEN_WIDTH+x;
        w.bg_mode=Some(2);w.dots+=1;
        if w.scene_words.len()<SCREEN_WIDTH*SCREEN_HEIGHT*2{
            w.scene_words.extend([word,(u32::from(color)<<16)|u32::from(under)]);
        }
    }

    // Classify only the Jungle Hijinxs character bank and two scrolling maps.
    // Both graphics signatures are stable across camera motion, DK poses and HUD DMA.
    pub(crate) fn set_country_trace(&mut self) {
        self.set_reframe_trace(true, true, true);
        if let Some(w) = &mut self.reframe_work {
            w.country = true;
            w.full_scene = true;
        }
    }

    fn capture_country_dot(
        &mut self,
        x: usize,
        y: usize,
        source: PixelSource,
        color: u16,
        unclipped: bool,
        transfer: u32,
        opaque_sub: bool,
    ) {
        use super::background::{ScreenPixel, ScreenTarget};
        let mut word = 0u32;
        let mut actor = None;
        let valid = self.bg_mode == 1
            && !self.use_high_res_output
            && self.setini == 0
            && self.inidisp & 0x8f == 15
            && unclipped
            && !opaque_sub
            && self.bg_char_base[..2] == [0x3000, 0x3000]
            && self.bg_tilemap_base[..2] == [0x6c00, 0x7400]
            && !self.bg_tile_size_16[0]
            && self.vram[0x6100..0x6104] == [0x63, 0xfc, 0x43, 0x5c]
            && self.vram[0x6700..0x6704] == [0x92, 0x73, 0x9a, 0x7b];
        if valid {
            let mut ground = ScreenPixel { source, color };
            if let PixelSource::Obj {
                palette: 1,
                priority: 3,
            } = source
            {
                let s = self.reframe_obj_provenance(x);
                if s.tile_word < 0x200 && s.color_index > 0 {
                    actor = Some(s);
                    let cursor = self.cgram_render_index.get();
                    ground = self.resolve_tiled_layers(
                        ScreenTarget::Main,
                        x as u16,
                        y as u16,
                        None,
                        true,
                    );
                    self.cgram_render_index.set(cursor);
                }
            }
            if !matches!(ground.source, PixelSource::Obj { .. }) {
                let (x, y) = (x as u16, y as u16);
                let mut uv = self.effective_offsets(1, x, y);
                let mut surface = 0u32;
                let mut trail_core = false;
                let mut allow = true;
                if let PixelSource::Bg(bg) = ground.source {
                    let (u, v) = self.effective_offsets(bg, x, y);
                    let entry = self.read_bg_map_entry(bg, u >> 3, v >> 3);
                    let pal = (entry >> 10) & 7;
                    // Edge tiles mix leaves, shadow and soil in the same palette.
                    let r = ground.color & 31;
                    let g = (ground.color >> 5) & 31;
                    let b = (ground.color >> 10) & 31;
                    let soil = matches!(pal, 2 | 7) && r >= 6 && r > g && g > b;
                    if bg == 0 && (soil || matches!(pal, 5 | 6)) {
                        uv = (u, v);
                        surface = if soil { 1 } else { 2 };
                        // Repeated interior trail tiles anchor connected dirt. Several
                        // palm trunks and branches use the same brown palette.
                        trail_core = soil
                            && pal == 2
                            && matches!(entry & 1023,
                            17..=19 | 166..=168 | 221 | 277 | 281..=282 | 345 | 482..=488);
                    } else if bg == 2 && entry & 0x2000 != 0 {
                        allow = false; // Foremost BG3 is reserved for interface art.
                    }
                    if self.mosaic_bg_enabled(bg) && self.mosaic_h_block_size() > 1 {
                        allow = false;
                    }
                }
                if allow {
                    let c = u32::from(ground.color);
                    let level = ((c & 31) * 2 + ((c >> 5) & 31) * 5 + (c >> 10)) / 16;
                    word = 1
                        | (u32::from(uv.0 & 1023) << 1)
                        | (u32::from(uv.1 & 1023) << 11)
                        | (surface << 21)
                        | (level.min(15) << 23)
                        | (1 << 27);
                    if actor.is_some() {
                        word |= 1 << 31;
                    }
                    if trail_core {
                        word |= 1 << 30;
                    }
                }
            }
        }
        let w = self.reframe_work.as_mut().unwrap();
        w.unsupported |= w.dots != y * SCREEN_WIDTH + x;
        w.dots += 1;
        w.bg_mode = Some(1);
        if w.scene_words.len() < SCREEN_WIDTH * SCREEN_HEIGHT * 2 {
            w.scene_words.extend([word, transfer]);
        }
        if let Some(source) = actor {
            w.pixels.push(ObjTracePixel {
                x: x as u16,
                y: y as u16,
                source,
                cgram_color: color,
                replaceable: word != 0,
                transfer,
            });
        }
    }

    /// Dialogue records carry the already composed scene behind the replaceable
    /// BG3 ink. Reuse the normal winner on transparent dots and resolve the
    /// lower layers only where BG3 actually won on either screen.
    pub(super) fn capture_dialogue_backing(
        &mut self, x: u16, y: u16, main: super::background::ScreenPixel,
        sub: super::background::ScreenPixel, displayed: u16,
    ) {
        use super::background::ScreenTarget;
        let work = self.reframe_work.as_ref().unwrap();
        let at = 2 * (usize::from(y) * SCREEN_WIDTH + usize::from(x));
        if work.scene_words.get(at).is_none_or(|w| w & 0xc0000000 != 0xc0000000) {
            return;
        }
        let backing = if main.source == PixelSource::Bg(2) || sub.source == PixelSource::Bg(2) {
            let cursor = self.cgram_render_index.get();
            let evidence = (work.bg_word.get(), work.scene_sub_safe.get());
            let below = |screen: ScreenTarget, winner: super::background::ScreenPixel| {
                if winner.source == PixelSource::Bg(2) {
                    self.resolve_tiled_layers(screen, x, y, Some(2), false)
                } else {
                    winner
                }
            };
            let color = self.compose_pixels(x, y, below(ScreenTarget::Main, main), below(ScreenTarget::Sub, sub));
            self.cgram_render_index.set(cursor);
            work.bg_word.set(evidence.0);
            work.scene_sub_safe.set(evidence.1);
            color
        } else {
            displayed
        };
        self.reframe_work.as_mut().unwrap().scene_words[at + 1] = u32::from(backing) << 17;
    }

    pub(super) fn capture_reframe_dot(
        &mut self,
        x: usize,
        y: usize,
        source: PixelSource,
        cgram_color: u16,
        unclipped: bool,
        transfer: u32,
        uses_opaque_sub: bool,
    ) {
        if self.reframe_work.as_ref().is_some_and(|w| w.country) {
            self.capture_country_dot(x, y, source, cgram_color, unclipped, transfer, uses_opaque_sub);
            return;
        }
        if self.reframe_work.as_ref().is_some_and(|w|w.flight){
            self.capture_flight_dot(x,y,source,cgram_color,unclipped,transfer);return;
        }
        let full_brightness = self.inidisp & 0x8f == 0x0f;
        let per_pixel = self.reframe_work.as_ref().is_some_and(|w| w.per_pixel);
        let affine = self.bg_mode == 7 && self.reframe_work.as_ref().is_some_and(|w| w.routines);
        let allowed = (matches!(self.bg_mode, 0 | 1) || affine)
            && !self.use_high_res_output
            && self.setini == 0
            && (per_pixel
                || (self.ts == 0
                    && self.tmw == 0
                    && self.tsw == 0
                    && self.cgwsel == 0
                    && self.cgadsub == 0
                    && self.mosaic & 0x0f == 0
                    && full_brightness));
        let obj = if allowed && !affine
            && self.reframe_work.as_ref().is_some_and(|w| w.capture_obj)
            && matches!(source, PixelSource::Obj { .. })
        {
            Some(self.reframe_obj_provenance(x))
        } else {
            None
        };
        let work = self.reframe_work.as_mut().expect("trace enabled");
        let initial_mode = *work.bg_mode.get_or_insert(self.bg_mode);
        work.unsupported |= !allowed
            || initial_mode != self.bg_mode
            || work.dots != y * SCREEN_WIDTH + x
            || obj.is_some_and(|source| source.color_index == 0);
        if work.scenery {
            let interior = (56..168).contains(&y);
            if interior && matches!(source, PixelSource::Bg(2 | 3)) {
                work.scene_ui_dots += 1;
            }
            if interior && matches!(source, PixelSource::Obj { .. }) {
                work.scene_obj_dots += 1;
            }
            // Keep protected subscreen contributors, including an opaque black source.
            // Only the original unblended scenery color may enter the corner filter.
            let mut value = if allowed
                && (interior || work.full_scene)
                && full_brightness
                && unclipped
                && (!uses_opaque_sub || work.scene_sub_safe.get())
                && matches!(source, PixelSource::Bg(0 | 1))
            {
                work.bg_word.get()
            } else {
                0
            };
            if work.routines && allowed && full_brightness && unclipped {
                let letter = work.letter_cell.get();
                if letter != 0 && (letter & (1<<28) == 0 || matches!(source, PixelSource::Bg(2)))
                    && (letter & (1<<30) == 0 || !matches!(source, PixelSource::Bg(2)) || matches!(cgram_color,0x3800|0x7fff)) {
                    value = letter | (u32::from(matches!(source, PixelSource::Bg(2)) && cgram_color == 0x7fff)<<29);
                }
            }
            if work.scene_words.len() < SCREEN_WIDTH * SCREEN_HEIGHT * 2 {
                work.scene_words.push(value);
                work.scene_words.push(if value != 0 {
                    (u32::from(cgram_color & 0x7fff) << 17) | transfer
                } else {
                    0
                });
            }
        }
        work.dots += 1;
        if let Some(source) = obj {
            work.pixels.push(ObjTracePixel {
                x: x as u16,
                y: y as u16,
                source,
                cgram_color,
                replaceable: unclipped && full_brightness,
                transfer,
            });
        }
    }

    pub(super) fn capture_reframe_chr_row(&mut self, row: ObjChrRow) {
        let Some(work) = &mut self.reframe_work else {
            return;
        };
        if !work.chr_ambiguous && work.chr_rows.len() < 34 * SCREEN_HEIGHT {
            work.chr_rows.push(row);
        } else {
            work.chr_ambiguous = true;
        }
    }

    pub(super) fn note_reframe_scene_scroll(&mut self) {
        if self.position.scanline < self.vblank_start_line()
            && let Some(w) = self.reframe_work.as_mut()
            && w.scenery
            && w.dots > 0
        {
            w.scene_unstable = true;
        }
    }

    pub(super) fn note_reframe_oam_write(&mut self) {
        if self
            .reframe_work
            .as_ref()
            .is_some_and(|work| work.per_pixel)
        {
            self.note_reframe_video_memory_write();
        }
    }

    pub(super) fn note_reframe_video_memory_write(&mut self) {
        // VBlank is between trace frames. Only the existing commit paths call this;
        // writes spanning active evidence are ambiguous even if ultimately restored.
        let active = self.position.scanline < self.vblank_start_line();
        if active
            && let Some(work) = &mut self.reframe_work
            && (!work.chr_rows.is_empty() || work.dots > 0)
        {
            work.chr_ambiguous = true;
        }
    }

    pub(super) fn finish_reframe_trace(&mut self) {
        let Some(work) = self.reframe_work.as_mut() else {
            return;
        };
        // Mode 0 is eligible only with stable active-display evidence. Mode 1 keeps
        // the earlier diagnostic coverage even when its content samples are ambiguous.
        let eligible_mode = work
            .bg_mode
            .filter(|mode| *mode != 0 || !work.chr_ambiguous);
        self.reframe_done = if let Some(bg_mode) = eligible_mode
            && !work.unsupported
            && work.dots == SCREEN_WIDTH * SCREEN_HEIGHT
        {
            Some(ObjTraceFrame {
                bg_mode,
                visible_obj: std::mem::take(&mut work.pixels),
                chr_rows: if work.chr_ambiguous {
                    Vec::new()
                } else {
                    std::mem::take(&mut work.chr_rows)
                },
                chr_stable: !work.chr_ambiguous,
                scenery: std::mem::take(&mut work.scene_words),
                scenery_ui_dots: work.scene_ui_dots,
                scenery_obj_dots: work.scene_obj_dots,
                scenery_unstable: work.scene_unstable,
            })
        } else {
            work.pixels.clear();
            None
        };
        work.dots = 0;
        work.bg_mode = None;
        work.chr_rows.clear();
        work.chr_ambiguous = false;
        work.unsupported = false;
        work.scene_words.clear();
        work.scene_ui_dots = 0;
        work.scene_obj_dots = 0;
        work.scene_unstable = false;
        work.bg_word.set(0);
    }

    pub(crate) fn set_reframe_trace(&mut self, enabled: bool, per_pixel: bool, scenery: bool) {
        self.reframe_done = None;
        self.reframe_work = (enabled || scenery).then(|| ObjTraceWork {
            per_pixel,
            capture_obj: enabled,
            scenery,
            ..ObjTraceWork::default()
        });
    }

    pub(crate) fn enable_reframe_full_scene(&mut self, routines: bool) {
        if let Some(work) = self.reframe_work.as_mut() {
            work.full_scene = true;
            work.routines = routines;
        }
    }

    pub(crate) fn take_reframe_trace(&mut self) -> Option<ObjTraceFrame> {
        self.reframe_done.take()
    }
}
