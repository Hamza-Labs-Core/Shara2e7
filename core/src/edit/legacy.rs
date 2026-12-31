// SPDX-License-Identifier: MPL-2.0
//! PowerPoint 97–2003. Resolve the live persist directory before reading any
//! slides. Deleted slides and superseded edits must never reappear.
use super::*;
use cfb::CompoundFile;
use std::io::Read;

fn word(data: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        *data
            .get(at..)
            .and_then(|d| d.first_chunk())
            .context("short PPT word")?,
    ))
}
fn dword(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        *data
            .get(at..)
            .and_then(|d| d.first_chunk())
            .context("short PPT dword")?,
    ))
}

// Bound the *actual* DIFAT chain too. Even if the header lies, the number
// of FAT entries allocated by the CFB reader must stay linear in file size.
pub(crate) fn check_container(data: &[u8]) -> Result<()> {
    ensure!(
        data.len() <= crate::MAX_INPUT
            && data.len() >= 512
            && data.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]),
        "invalid CFB size"
    );
    let size = match word(data, 30)? {
        9 => 512,
        12 => 4096,
        _ => bail!("invalid CFB sector size"),
    };
    ensure!(data.len().is_multiple_of(size), "partial sector");
    let sectors = data.len() / size;
    let fat = sectors.div_ceil(size / 4) + 1;
    let max = fat.div_ceil(size / 4 - 1);
    ensure!(
        (dword(data, 40)? as usize) < sectors
            && dword(data, 44)? as usize <= fat
            && (dword(data, 64)? as usize) < sectors
            && dword(data, 72)? as usize <= max,
        "oversized FAT"
    );
    let mut next = dword(data, 68)?;
    let mut seen = HashSet::new();
    while next < u32::MAX - 1 {
        ensure!(
            (next as usize) < sectors - 1 && seen.len() < max && seen.insert(next),
            "invalid DIFAT"
        );
        next = dword(data, (next as usize + 2) * size - 4)?;
    }
    Ok(())
}
fn stream(file: &mut CompoundFile<Cursor<&[u8]>>, name: &str, limit: usize) -> Result<Vec<u8>> {
    let input = file.open_stream(name)?;
    let length = input.len();
    ensure!(length <= limit as u64, "excessive PPT stream");
    let mut bytes = vec![0; length as usize];
    input.take(length).read_exact(&mut bytes)?;
    Ok(bytes)
}

struct Record<'a> {
    kind: u16,
    instance: u16,
    data: &'a [u8],
    children: Vec<Record<'a>>,
}
impl<'a> Record<'a> {
    fn at(bytes: &'a [u8], at: usize) -> Result<Self> {
        let h = bytes.get(at..).context("bad PPT offset")?;
        let len = dword(h, 4)? as usize;
        Ok(Self {
            kind: word(h, 2)?,
            instance: word(h, 0)? >> 4,
            data: h[8..].get(..len).context("invalid PPT record length")?,
            children: vec![],
        })
    }
    fn expand(&mut self, depth: usize, budget: &mut usize) -> Result<()> {
        ensure!(depth <= 24, "PPT nesting");
        let mut rest = self.data;
        while !rest.is_empty() {
            *budget = budget.checked_sub(1).context("PPT record limit")?;
            let mut item = Self::at(rest, 0)?;
            // Only descend into structural records. In particular, never
            // interpret embedded storage, macros or picture bytes as records.
            if matches!(
                item.kind,
                0xf000
                    ..=0xf004
                        | 0xf00d
                        | 0xf011
                        | 1000
                        | 1006
                        | 1008
                        | 1010
                        | 1016
                        | 1035
                        | 1036
                        | 2005
                        | 4080
            ) {
                item.expand(depth + 1, budget)?;
            }
            rest = &rest[item.data.len() + 8..];
            self.children.push(item);
        }
        Ok(())
    }
    fn child(&self, kind: u16) -> Option<&Self> {
        self.children.iter().find(|r| r.kind == kind)
    }
    fn find(&self, kind: u16) -> Option<&Self> {
        self.child(kind)
            .or_else(|| self.children.iter().find_map(|c| c.find(kind)))
    }
    fn u32(&self, at: usize) -> Result<u32> {
        dword(self.data, at)
    }
}

fn directory(user: &[u8], data: &[u8]) -> Result<(usize, HashMap<u32, usize>)> {
    let current = Record::at(user, 0)?;
    ensure!(
        current.kind == 4086 && current.u32(4)? == 0xe391_c05f,
        "invalid or encrypted binary presentation"
    );
    let mut offset = current.u32(8)? as usize;
    let mut visited = HashSet::new();
    let mut map = HashMap::new();
    let mut root = None;
    let mut left = 131072usize;
    loop {
        ensure!(
            visited.len() < 4096 && visited.insert(offset),
            "cyclic user edits"
        );
        let edit = Record::at(data, offset)?;
        ensure!(
            edit.kind == 4085 && edit.data.len() == 28,
            "unsupported user edit"
        );
        let id = *root.get_or_insert(edit.u32(16)?);
        let dir = Record::at(data, edit.u32(12)? as usize)?;
        ensure!(matches!(dir.kind, 6001 | 6002), "invalid persist directory");
        let mut entries = dir.data;
        while !entries.is_empty() {
            let entry = dword(entries, 0)?;
            let start = entry & 0xfffff;
            let count = entry >> 20;
            ensure!(
                count != 0 && start > 0 && start + count <= 0x100000,
                "invalid persist range"
            );
            left = left.checked_sub(count as usize).context("persist limit")?;
            entries = &entries[4..];
            for key in start..start + count {
                map.entry(key).or_insert(dword(entries, 0)? as usize);
                entries = &entries[4..];
            }
        }
        offset = edit.u32(8)? as usize;
        if offset == 0 {
            return Ok((*map.get(&id).context("missing document")?, map));
        }
    }
}

fn arabic(s: &str) -> bool {
    s.chars().any(
        |ch| matches!(ch,'\u{0600}'..='\u{08ff}'|'\u{fb50}'..='\u{fdff}'|'\u{fe70}'..='\u{feff}'),
    )
}
fn text(r: &Record<'_>, arabic_font: bool) -> Result<String> {
    ensure!(
        r.data.len() <= MAX_SLIDE_BODY_TEXT_BYTES * 2,
        "oversized PPT text"
    );
    let mut s = if r.kind == 4000 {
        ensure!(r.data.len().is_multiple_of(2), "odd UTF-16 length");
        let chars = r
            .data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| u16::from_le_bytes(*v));
        char::decode_utf16(chars)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    } else {
        // TextBytesAtom is normally compressed Unicode. Some older Arabic
        // producers store ANSI bytes with an ARABIC_CHARSET font instead.
        let encoded = if arabic_font {
            encoding_rs::WINDOWS_1256
        } else {
            encoding_rs::WINDOWS_1252
        };
        encoded.decode_without_bom_handling(r.data).0.into_owned()
    };
    s = s.replace(['\r', '\u{b}'], "\n");
    s.retain(|c| matches!(c, '\t' | '\n') || !c.is_control());
    Ok(s)
}

struct Page<'a> {
    id: u32,
    body: Record<'a>,
    outline: Vec<String>,
}
fn pages<'a>(
    doc: &Record<'a>,
    data: &'a [u8],
    ids: &HashMap<u32, usize>,
    charset: bool,
    budget: &mut usize,
) -> Result<[Vec<Page<'a>>; 3]> {
    let mut lists: [Vec<Page<'a>>; 3] = Default::default();
    let mut offsets = HashSet::new();
    let mut remaining = crate::MAX_INPUT;
    for list in doc.children.iter().filter(|r| r.kind == 4080) {
        let items = lists
            .get_mut(usize::from(list.instance))
            .context("bad slide list")?;
        for r in &list.children {
            if r.kind == 1011 {
                ensure!(items.len() < MAX_EDIT_SLIDES, "too many pages");
                let offset = *ids.get(&r.u32(0)?).context("missing page")?;
                ensure!(offsets.insert(offset), "repeated page");
                let mut body = Record::at(data, offset)?;
                ensure!(
                    matches!(
                        (list.instance, body.kind),
                        (0, 1006) | (1, 1016 | 1006) | (2, 1008)
                    ),
                    "bad page type"
                );
                remaining = remaining
                    .checked_sub(body.data.len())
                    .context("page budget")?;
                body.expand(0, budget)?;
                items.push(Page {
                    id: r.u32(12)?,
                    body,
                    outline: vec![],
                });
            } else if let Some(page) = items.last_mut() {
                if r.kind == 3999 {
                    ensure!(page.outline.len() < MAX_ELEMENTS_PER_SLIDE, "outline limit");
                    page.outline.push(String::new());
                } else if matches!(r.kind, 4000 | 4008) {
                    let line = page.outline.last_mut().context("missing text header")?;
                    line.push_str(&text(r, charset)?);
                    ensure!(
                        line.len() <= MAX_SLIDE_BODY_TEXT_BYTES,
                        "outline text limit"
                    );
                }
            }
        }
    }
    Ok(lists)
}

fn bitmap(dib: &[u8]) -> Result<Vec<u8>> {
    let header = dword(dib, 0)?;
    let (depth, used, masks, entry) = match header {
        12 => (word(dib, 10)?, 0, 0, 3),
        40..=124 => (
            word(dib, 14)?,
            dword(dib, 32)?,
            if header == 40 && dword(dib, 16)? == 3 {
                12
            } else {
                0
            },
            4,
        ),
        _ => bail!("unsupported DIB header"),
    };
    let palette = if used == 0 && depth <= 8 {
        1 << depth
    } else {
        used.min(256)
    };
    let pixels = 14 + header + palette * entry + masks;
    let size = dib.len() as u32 + 14;
    ensure!(pixels < size, "truncated DIB");
    let mut out = b"BM".to_vec();
    for n in [size, 0, pixels] {
        out.extend(n.to_le_bytes());
    }
    out.extend(dib);
    Ok(out)
}
type Blip = (ImageFormat, Arc<[u8]>);
fn blip(record: &Record<'_>, remaining: &mut usize) -> Result<Option<Blip>> {
    let uid = if record.instance & 1 == 1 { 32 } else { 16 };
    let limit = MAX_IMAGE_BYTES.min(*remaining);
    let bytes = match record.kind {
        0xf01a | 0xf01b => {
            let header = record.data.get(uid..).context("missing metafile header")?;
            let length = dword(header, 0)? as usize;
            ensure!(length <= limit, "metafile too large");
            let data = header.get(34..).context("short metafile header")?;
            let mut out = Vec::new();
            if header[32] == 0 {
                flate2::read::ZlibDecoder::new(data)
                    .take(length as u64 + 1)
                    .read_to_end(&mut out)?;
            } else {
                ensure!(data.len() == length, "bad metafile size");
                out.extend(data);
            }
            ensure!(out.len() == length, "incomplete metafile");
            out
        }
        0xf01d..=0xf01f | 0xf02a => {
            let raw = record.data.get(uid + 1..).context("short bitmap")?;
            ensure!(raw.len() <= limit, "bitmap too large");
            if record.kind == 0xf01f {
                bitmap(raw)?
            } else {
                raw.to_vec()
            }
        }
        _ => return Ok(None),
    };
    *remaining = remaining.checked_sub(bytes.len()).context("media limit")?;
    let format = ImageFormat::of(&bytes).context("invalid PowerPoint image")?;
    ensure!(
        matches!(
            format,
            ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::Bmp
                | ImageFormat::Wmf
                | ImageFormat::Emf
        ),
        "unsupported PPT image"
    );
    Ok(Some((format, bytes.into())))
}
type Pictures = HashMap<u32, Blip>;
fn pictures(doc: &Record<'_>, data: &[u8]) -> Result<Pictures> {
    let mut result = Pictures::new();
    let mut remaining = MAX_DECK_PICTURE_BYTES;
    if let Some(store) = doc.find(0xf001) {
        for (index, entry) in store.children.iter().enumerate() {
            if entry.kind != 0xf007 || entry.u32(20)? == 0 {
                continue;
            }
            let start = 36 + usize::from(*entry.data.get(33).context("short BSE")?);
            let pic = if entry.data.len() > start {
                Record::at(entry.data, start)?
            } else {
                Record::at(data, entry.u32(28)? as usize)?
            };
            if let Some(image) = blip(&pic, &mut remaining)? {
                result.insert(index as u32 + 1, image);
            }
        }
    }
    Ok(result)
}

type Color = [u8; 4];
fn color(raw: u32, scheme: &[u8], fallback: Color) -> Color {
    let [r, g, b, flags] = raw.to_le_bytes();
    if flags == 0 {
        [r, g, b, 255]
    } else if flags & 8 != 0 && r < 8 {
        let i = usize::from(r) * 4;
        scheme
            .get(i..i + 3)
            .map_or(fallback, |v| [v[0], v[1], v[2], 255])
    } else {
        fallback
    }
}
fn properties(r: &Record<'_>) -> Result<HashMap<u16, u32>> {
    let mut props = HashMap::new();
    for table in r
        .children
        .iter()
        .filter(|c| matches!(c.kind, 0xf00b | 0xf121 | 0xf122))
    {
        let fields = table
            .data
            .get(..usize::from(table.instance) * 6)
            .context("truncated FOPT")?;
        for item in fields.as_chunks::<6>().0 {
            let key = word(item, 0)?;
            if key & 0x8000 == 0 {
                props.insert(key & 0x3fff, dword(item, 2)?);
            }
        }
    }
    Ok(props)
}

#[derive(Clone, Copy)]
struct Scale {
    x: f32,
    y: f32,
    sx: f32,
    sy: f32,
}
impl Scale {
    fn bounds(self, r: &Record<'_>) -> Result<Box2> {
        let small = r.kind == 0xf010 && r.data.len() == 8;
        let value = |i: usize| -> Result<f32> {
            Ok(if small {
                word(r.data, i * 2)? as i16 as f32
            } else {
                r.u32(i * 4)? as i32 as f32
            })
        };
        let (left, top) = if r.kind == 0xf010 {
            (value(1)?, value(0)?)
        } else {
            (value(0)?, value(1)?)
        };
        let right = value(2)?;
        let bottom = value(3)?;
        Ok(Box2::new(
            self.x + left.min(right) * self.sx,
            self.y + top.min(bottom) * self.sy,
            ((right - left) * self.sx).abs().max(0.1),
            ((bottom - top) * self.sy).abs().max(0.1),
        ))
    }
    fn frame(self, r: &Record<'_>) -> Result<Option<Box2>> {
        r.child(0xf010)
            .or_else(|| r.child(0xf00f))
            .map(|a| self.bounds(a))
            .transpose()
    }
    fn group(self, r: &Record<'_>) -> Result<Self> {
        let (Some(area), Some(coords)) = (self.frame(r)?, r.child(0xf009)) else {
            return Ok(self);
        };
        let local = Self {
            x: 0.,
            y: 0.,
            sx: 1.,
            sy: 1.,
        }
        .bounds(coords)?;
        let sx = area.w / local.w;
        let sy = area.h / local.h;
        Ok(Self {
            x: area.x - local.x * sx,
            y: area.y - local.y * sy,
            sx,
            sy,
        })
    }
}
const UNIT: f32 = 96. / 576.;
const PAGE: Scale = Scale {
    x: 0.,
    y: 0.,
    sx: UNIT,
    sy: UNIT,
};
struct Placed {
    area: Box2,
    kind: ElementKind,
    flip: Flip,
    angle: f32,
    role: Option<Starter>,
}
fn shape(preset: u16) -> ShapeKind {
    match preset {
        0 | 202 => ShapeKind::TextBox,
        2 => ShapeKind::RoundRect,
        3 => ShapeKind::Ellipse,
        4 => ShapeKind::Diamond,
        20 | 32..=40 => ShapeKind::Line,
        13 => ShapeKind::Arrow,
        n => {
            let name = match n {
                5 => "triangle",
                6 => "rtTriangle",
                7 => "parallelogram",
                8 => "trapezoid",
                9 => "hexagon",
                10 => "octagon",
                11 => "plus",
                12 => "star5",
                16 => "cube",
                19 => "arc",
                21 => "plaque",
                22 => "can",
                23 => "donut",
                55 => "chevron",
                66 => "leftArrow",
                67 => "downArrow",
                68 => "upArrow",
                69 => "leftRightArrow",
                70 => "upDownArrow",
                75 => "quadArrow",
                85 => "leftBracket",
                86 => "rightBracket",
                87 => "leftBrace",
                88 => "rightBrace",
                109 => "flowChartProcess",
                110 => "flowChartDecision",
                111 => "flowChartInputOutput",
                _ => return ShapeKind::Rect,
            };
            Ready::find(name).map_or(ShapeKind::Rect, ShapeKind::Ready)
        }
    }
}

fn grid(objects: &[Placed]) -> Option<Placed> {
    // In PowerPoint 97 a table is a marked group of cell rectangles and
    // border lines. Keep irregular groups as individual editable shapes.
    let mut cells = Vec::new();
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for el in objects {
        let ElementKind::Shape {
            shape,
            paragraphs,
            fill,
            ..
        } = &el.kind
        else {
            return None;
        };
        if *shape == ShapeKind::Line {
            continue;
        }
        let a = el.area;
        validate_bounds(a).ok()?;
        xs.push(a.x);
        ys.push(a.y);
        let mut cell = TableCell::text(String::new(), false);
        if !paragraphs.is_empty() {
            cell.paragraphs.clone_from(paragraphs)
        }
        cell.fill = *fill;
        cells.push((a, cell));
    }
    for values in [&mut xs, &mut ys] {
        values.sort_by(f32::total_cmp);
        values.dedup_by(|a, b| (*a - *b).abs() < 0.05);
    }
    if cells.is_empty() || xs.len() > 64 || ys.len() > 256 || xs.len() * ys.len() != cells.len() {
        return None;
    }
    cells.sort_by(|(a, _), (b, _)| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    let widths: Vec<_> = cells.iter().take(xs.len()).map(|(a, _)| a.w).collect();
    let mut rows = vec![];
    for (i, line) in cells.chunks_exact(xs.len()).enumerate() {
        if line
            .iter()
            .zip(&xs)
            .any(|((a, _), x)| (a.x - x).abs() > 0.05 || (a.y - ys[i]).abs() > 0.05)
        {
            return None;
        }
        rows.push(TableRow {
            origin: Default::default(),
            height: line[0].0.h,
            cells: line.iter().map(|(_, c)| c.clone()).collect(),
        });
    }
    let area = Box2::new(
        xs[0],
        ys[0],
        widths.iter().sum(),
        rows.iter().map(|r| r.height).sum(),
    );
    Some(Placed {
        area,
        kind: ElementKind::Table {
            style: Default::default(),
            rtl: false,
            col_widths: widths,
            rows,
        },
        angle: 0.,
        flip: Default::default(),
        role: None,
    })
}
struct Drawing<'a> {
    media: &'a Pictures,
    charset: bool,
    scheme: &'a [u8],
    outline: Vec<Option<&'a str>>,
    master: bool,
    show: bool,
    inherit: bool,
    anchors: HashMap<u32, Box2>,
    background: Background,
    text_left: usize,
    paragraphs_left: usize,
    objects: Vec<Placed>,
    work: &'a mut usize,
}
impl Drawing<'_> {
    fn walk(&mut self, r: &Record<'_>, mut scale: Scale) -> Result<()> {
        *self.work = self.work.checked_sub(1).context("drawing limit")?;
        if r.kind == 0xf004 {
            return self.object(r, scale);
        }
        let start = self.objects.len();
        let mut table = false;
        if r.kind == 0xf003
            && let Some(head) = r.child(0xf004)
        {
            scale = scale.group(head)?;
            table = properties(head)?.get(&0x39f).is_some_and(|v| v & 1 != 0);
        }
        for c in &r.children {
            self.walk(c, scale)?
        }
        if table && let Some(t) = grid(&self.objects[start..]) {
            self.objects.truncate(start);
            self.objects.push(t);
        }
        Ok(())
    }
    fn object(&mut self, r: &Record<'_>, scale: Scale) -> Result<()> {
        let Some(sp) = r.child(0xf00a) else {
            return Ok(());
        };
        let flags = sp.u32(4)?;
        if flags & 0xd != 0 {
            return Ok(());
        }
        // Master shapes are visited once per referencing slide. Account for their
        // option arrays as well as the shapes themselves before allocating.
        for options in r
            .children
            .iter()
            .filter(|c| matches!(c.kind, 0xf00b | 0xf121 | 0xf122))
        {
            *self.work = self
                .work
                .checked_sub(usize::from(options.instance))
                .context("drawing limit")?;
        }
        let props = properties(r)?;
        let prop = |k| props.get(&k).copied();
        let paint = |key, fallback| prop(key).map(|v| color(v, self.scheme, fallback));
        if flags & 0x400 != 0 {
            if self.master == self.inherit {
                if let Some((format, bytes)) = prop(0x186).and_then(|id| self.media.get(&id)) {
                    self.background = Background::Picture {
                        format: *format,
                        bytes: bytes.clone(),
                        opacity: 255,
                        mode: PictureMode::Stretch,
                    };
                } else if let Some(fill) = paint(0x181, [255; 4]) {
                    self.background = Background::Solid(fill);
                }
            }
            return Ok(());
        }
        let placeholder = r.find(3011);
        let mut frame = scale.frame(r)?;
        if self.master {
            if let Some(area) = frame {
                self.anchors.insert(sp.u32(0)?, area);
            }
            if placeholder.is_some() || !self.show {
                return Ok(());
            }
        } else if frame.is_none() {
            frame = prop(0x301).and_then(|id| self.anchors.get(&id).copied());
        }
        let slot = placeholder.and_then(|p| p.data.get(4)).copied();
        let role = match slot {
            Some(13) => Some(Starter::Title),
            Some(15) => Some(Starter::CenteredTitle),
            Some(16) => Some(Starter::Subtitle),
            Some(14 | 17 | 19) => Some(Starter::Body(1)),
            _ => None,
        };
        let title = matches!(role, Some(Starter::Title | Starter::CenteredTitle));
        let area = frame.unwrap_or_else(|| {
            Box2::new(
                48.,
                if title { 28. } else { 124. },
                592.,
                if title { 84. } else { 340. },
            )
        });
        let kind = if let Some((format, bytes)) = prop(0x104)
            .or_else(|| prop(0x186))
            .and_then(|id| self.media.get(&id))
        {
            ElementKind::Image {
                format: *format,
                bytes: bytes.clone(),
                alt: String::new(),
                crop: Default::default(),
                effects: Default::default(),
                lock_ratio: true,
            }
        } else {
            let mut value = String::new();
            if let Some(tb) = r.child(0xf00d) {
                for atom in &tb.children {
                    if matches!(atom.kind, 4000 | 4008) {
                        value.push_str(&text(atom, self.charset)?);
                    } else if atom.kind == 3998
                        && !self.master
                        && let Some(line) = self
                            .outline
                            .get_mut(atom.u32(0)? as usize)
                            .and_then(Option::take)
                    {
                        value.push_str(line);
                    }
                    ensure!(value.len() <= MAX_SLIDE_BODY_TEXT_BYTES, "too much text");
                }
            }
            if value.is_empty()
                && let Some(ph) = placeholder
                && !self.master
                && let Some(line) = self
                    .outline
                    .get_mut(ph.u32(0)? as usize)
                    .and_then(Option::take)
            {
                value.push_str(line);
            }
            if value.is_empty() && (frame.is_none() || placeholder.is_some()) {
                return Ok(());
            }
            let shape = if placeholder.is_some() {
                ShapeKind::TextBox
            } else {
                shape(sp.instance)
            };
            let line = shape == ShapeKind::Line;
            let visible =
                |id, mask: u32| prop(id).is_none_or(|v| v & (mask << 16) == 0 || v & mask != 0);
            let fill = if !line && visible(0x1bf, 16) {
                paint(0x181, [255; 4])
            } else {
                None
            };
            let ink = [0, 0, 0, 255];
            let stroke =
                if visible(0x1ff, 8) && (shape != ShapeKind::TextBox || prop(0x1c0).is_some()) {
                    Some((
                        paint(0x1c0, ink).unwrap_or(ink),
                        (prop(0x1cb).unwrap_or(9525) as f32 / 9525.).clamp(0.25, 96.),
                    ))
                } else {
                    None
                };
            self.text_left = self
                .text_left
                .checked_sub(value.len())
                .context("slide text limit")?;
            self.paragraphs_left = self
                .paragraphs_left
                .checked_sub(value.lines().count() + 1)
                .context("slide paragraph limit")?;
            let paragraphs = paragraphs(&value, if title { 36. } else { 22. })?;
            ElementKind::Shape {
                shape,
                fill,
                stroke,
                paragraphs,
            }
        };
        let angle = prop(4).unwrap_or_default() as i32 as f32 / 65536.;
        self.objects.push(Placed {
            area,
            angle,
            role,
            kind,
            flip: Flip {
                across: flags & 64 != 0,
                down: flags & 128 != 0,
            },
        });
        ensure!(
            self.objects.len() <= MAX_ELEMENTS_PER_SLIDE,
            "too many PPT objects"
        );
        Ok(())
    }
}
fn paragraphs(s: &str, size: f32) -> Result<Vec<TextParagraph>> {
    if s.is_empty() {
        return Ok(vec![]);
    }
    ensure!(
        s.split('\n').count() <= MAX_PARAGRAPHS_PER_BOX,
        "too many paragraphs"
    );
    Ok(s.split('\n')
        .map(|line| TextParagraph::plain(line, size, arabic(line)))
        .collect())
}
fn notes(body: &Record<'_>, charset: bool, out: &mut String) -> Result<()> {
    if body.kind == 0xf004
        && let Some(ph) = body.find(3011)
        && ph.data.get(4) != Some(&12)
    {
        return Ok(());
    }
    if matches!(body.kind, 4000 | 4008) {
        if !out.is_empty() {
            out.push('\n')
        }
        out.push_str(&text(body, charset)?);
        ensure!(out.len() <= MAX_SLIDE_NOTES_BYTES, "too much notes text");
    }
    for c in &body.children {
        notes(c, charset, out)?
    }
    Ok(())
}
fn scheme<'a>(body: &Record<'a>) -> Option<&'a [u8]> {
    body.children
        .iter()
        .find(|c| c.kind == 2032 && c.instance == 1)
        .map(|r| r.data)
}
pub(crate) fn convert(bytes: &[u8]) -> Result<Vec<u8>> {
    check_container(bytes)?;
    let mut file = CompoundFile::open(Cursor::new(bytes))?;
    let user = stream(&mut file, "Current User", 4096)?;
    let data = stream(&mut file, "PowerPoint Document", bytes.len())?;
    let images = if file.is_stream("Pictures") {
        stream(&mut file, "Pictures", bytes.len())?
    } else {
        vec![]
    };
    let (offset, ids) = directory(&user, &data)?;
    let mut doc = Record::at(&data, offset)?;
    ensure!(doc.kind == 1000, "missing DocumentContainer");
    let mut budget = 150_000;
    doc.expand(0, &mut budget)?;
    let size = doc.child(1001).context("missing DocumentAtom")?;
    let width = size.u32(0)? as f32 * UNIT;
    let height = size.u32(4)? as f32 * UNIT;
    let mut deck = DeckSession::new_blank(SlideAspect::Custom { width, height })?;
    deck.importing = true;
    let charset = doc.find(2005).is_some_and(|fonts| {
        fonts
            .children
            .iter()
            .any(|f| f.kind == 4023 && f.data.get(64) == Some(&178))
    });
    let [slides, masters, notes_pages] = pages(&doc, &data, &ids, charset, &mut budget)?;
    ensure!(!slides.is_empty(), "empty binary presentation");
    let media = pictures(&doc, &images)?;
    let mut work = 500_000;
    let mut remaining = 8192usize;
    for (index, page) in slides.iter().enumerate() {
        if index > 0 {
            deck.add_slide(None, SlideLayoutKind::Blank, false)?;
        }
        let atom = page.body.child(1007).context("missing SlideAtom")?;
        let flags = word(atom.data, 20)?;
        let master_id = atom.u32(12)?;
        let master = masters.iter().find(|m| m.id == master_id);
        let inherited = master.and_then(|m| scheme(&m.body));
        let palette = if flags & 2 != 0 {
            inherited
        } else {
            scheme(&page.body).or(inherited)
        }
        .unwrap_or_default();
        let mut drawing = Drawing {
            media: &media,
            charset,
            scheme: palette,
            outline: page.outline.iter().map(|s| Some(s.as_str())).collect(),
            master: true,
            show: flags & 1 != 0,
            inherit: flags & 4 != 0,
            anchors: HashMap::new(),
            background: Background::Solid(color(0x08000000, palette, [255; 4])),
            text_left: MAX_SLIDE_BODY_TEXT_BYTES,
            paragraphs_left: 8192,
            objects: vec![],
            work: &mut work,
        };
        if let Some(m) = master {
            drawing.walk(&m.body, PAGE)?;
        }
        drawing.master = false;
        drawing.walk(&page.body, PAGE)?;
        deck.set_background(index, drawing.background, false)?;
        for el in drawing.objects {
            remaining = remaining.checked_sub(1).context("too many shapes")?;
            deck.add_element(index, el.area, el.kind)?;
            let placed = deck.slides[index].elements.last_mut().context("shape")?;
            placed.flip = el.flip;
            placed.rotation_deg = el.angle;
            placed.starter = el.role;
            placed.title = matches!(el.role, Some(Starter::Title | Starter::CenteredTitle));
        }
        for (n, value) in drawing
            .outline
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .enumerate()
        {
            remaining = remaining.checked_sub(1).context("too many shapes")?;
            deck.add_element(
                index,
                Box2::new(
                    width * 0.06,
                    height * 0.05 + n as f32 * 72.,
                    width * 0.88,
                    68.,
                ),
                ElementKind::Shape {
                    shape: ShapeKind::TextBox,
                    fill: None,
                    stroke: None,
                    paragraphs: paragraphs(value, 24.)?,
                },
            )?;
        }
        if let Some(note) = notes_pages.iter().find(|p| {
            p.body
                .child(1009)
                .is_some_and(|a| a.u32(0).ok() == Some(page.id))
        }) {
            let mut value = String::new();
            notes(&note.body, charset, &mut value)?;
            if value.is_empty() {
                value = note.outline.join("\n");
            }
            deck.set_slide_notes(index, value)?;
        }
    }
    crate::write::write_pptx_bytes(&deck)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(kind: u16, data: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0x0f, 0];
        bytes.extend(kind.to_le_bytes());
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
        bytes
    }

    #[test]
    fn nesting_and_fanout_have_separate_limits() -> Result<()> {
        let mut bytes = record(4008, b"item");
        for _ in 0..30 {
            bytes = record(0xf003, &bytes);
        }
        let mut budget = 100;
        assert!(Record::at(&bytes, 0)?.expand(0, &mut budget).is_err());
        assert!(budget > 0);
        let wide = record(1006, &record(4008, b"item").repeat(101));
        let mut budget = 100;
        assert!(Record::at(&wide, 0)?.expand(0, &mut budget).is_err());
        assert_eq!(budget, 0);
        Ok(())
    }

    #[test]
    fn refuse_truncated_utf16_and_compressed_picture_overrun() -> Result<()> {
        use std::io::Write;
        let broken = record(4000, &[0x30]);
        assert!(text(&Record::at(&broken, 0)?, true).is_err());
        let mut data = vec![0; 16 + 34];
        data[16..20].copy_from_slice(&4u32.to_le_bytes());
        let mut encoder = flate2::write::ZlibEncoder::new(data, flate2::Compression::fast());
        encoder.write_all(&[0; 4096])?;
        let image = record(0xf01a, &encoder.finish()?);
        let mut left = MAX_DECK_MEDIA_BYTES;
        assert!(blip(&Record::at(&image, 0)?, &mut left).is_err());
        let mut dib = vec![0; 44];
        dib[..4].copy_from_slice(&40u32.to_le_bytes());
        dib[14] = 24;
        let bmp = bitmap(&dib)?;
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(dword(&bmp, 10)?, 54);
        assert_eq!(&bmp[14..], dib);
        Ok(())
    }
}
