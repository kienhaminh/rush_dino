//! A deck as a PowerPoint file. A slide is the picture of what is behind its words, with the
//! words over it as text to go on writing in (`web_page/words.js` says where they lie), and the
//! speaker's notes.
use std::fmt::Write as _;
use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage};
use serde::Deserialize;

use super::package::{Package, RELATIONS, Relation, escaped};
use crate::models::canvas::FrameSize;

const SHOW: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const THEME: &str = include_str!("pptx/theme.xml");
/// The longer side of a slide, as PowerPoint has it, in English Metric Units.
const SIDE: f64 = 12_192_000.0;
/// English Metric Units in a point.
const POINT: f64 = 12_700.0;
/// A picture larger than this is kept as a photo when that makes it much smaller.
const HEAVY: usize = 1024 * 1024;

pub struct Slide {
    /// Its own size in pixels: a drawing may have another one than the deck.
    pub size: FrameSize,
    /// A PNG of the slide without its words.
    pub picture: Vec<u8>,
    pub words: Vec<Words>,
    pub notes: String,
}

/// Where a slide of another size lies on those of the deck: as large as it fits, in the middle.
#[derive(Clone, Copy)]
struct Fit {
    /// English Metric Units in a pixel of the slide.
    unit: f64,
    left: f64,
    top: f64,
}

impl Fit {
    fn new(slide: FrameSize, deck: FrameSize, unit: f64) -> Self {
        let across = deck.width / slide.width.max(1.0);
        let scale = across.min(deck.height / slide.height.max(1.0));
        Self {
            unit: unit * scale,
            left: (deck.width - slide.width * scale) / 2.0 * unit,
            top: (deck.height - slide.height * scale) / 2.0 * unit,
        }
    }
}

/// The picture behind the words `id`, where the slide lies. It is a picture and not the background
/// of the slide, for which Quick Look now and then shows that of a slide before. It stays where it
/// is, and is said to be there for its look alone.
fn write_picture(id: usize, fit: Fit, size: FrameSize) -> String {
    let units = |pixels: f64| (pixels * fit.unit).round() as i64;
    format!(
        "<p:pic><p:nvPicPr><p:cNvPr id=\"{id}\" name=\"Background\"><a:extLst><a:ext \
         uri=\"{{C183D7F6-B498-43B3-948B-1728B52AA6E4}}\"><adec:decorative \
         xmlns:adec=\"http://schemas.microsoft.com/office/drawing/2017/decorative\" val=\"1\"/>\
         </a:ext></a:extLst></p:cNvPr><p:cNvPicPr><a:picLocks noRot=\"1\" noChangeAspect=\"1\" \
         noMove=\"1\" noResize=\"1\" noCrop=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill>\
         <a:blip r:embed=\"rId2\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>\
         <a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom \
         prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>",
        fit.left.round() as i64,
        fit.top.round() as i64,
        units(size.width),
        units(size.height),
    )
}

/// How much wider the box of a line is than the line, which must not wrap.
const SPARE: f64 = 0.25;

/// A text on a slide, in the pixels of the slide.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Words {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// How far its lists go in.
    hang: f64,
    /// Its lines end at its side, not only where they are broken.
    wraps: bool,
    align: String,
    /// How far its lines lie apart, beside those of its font.
    line: f64,
    title: bool,
    paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Paragraph {
    before: f64,
    mark: Option<Mark>,
    runs: Vec<Run>,
}

/// What stands before an item of a list: a sign, or a number counted in a way PowerPoint names.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Mark {
    color: String,
    sign: Option<String>,
    count: Option<String>,
    number: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Run {
    /// It only starts a new line.
    br: bool,
    text: String,
    size: f64,
    font: String,
    color: String,
    alpha: Option<f64>,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    spacing: f64,
    raised: Option<bool>,
    link: Option<String>,
}

/// Writes `slides` as a PowerPoint file whose slides are of `size` pixels.
pub fn presentation(size: FrameSize, slides: &[Slide]) -> Result<Vec<u8>, String> {
    let unit = SIDE / size.width.max(size.height).max(1.0);
    let mut package = Package::new();
    package.relations(
        "",
        &[Relation::new(
            "rId1",
            "officeDocument",
            "ppt/presentation.xml",
        )],
    )?;
    let noted = slides.iter().any(|slide| !slide.notes.trim().is_empty());
    let mut relations = vec![Relation::new(
        "rId1",
        "slideMaster",
        "slideMasters/slideMaster1.xml",
    )];
    let mut masters = "<p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/>\
                       </p:sldMasterIdLst>"
        .to_owned();
    if noted {
        relations.push(Relation::new(
            "rId2",
            "notesMaster",
            "notesMasters/notesMaster1.xml",
        ));
        masters
            .push_str("<p:notesMasterIdLst><p:notesMasterId r:id=\"rId2\"/></p:notesMasterIdLst>");
    }
    let mut list = String::new();
    for at in 1..=slides.len() {
        let _ = write!(list, "<p:sldId id=\"{}\" r:id=\"slide{at}\"/>", 255 + at);
        relations.push(Relation::new(
            format!("slide{at}"),
            "slide",
            format!("slides/slide{at}.xml"),
        ));
    }
    package.part(
        "ppt/presentation.xml",
        "officedocument.presentationml.presentation.main",
        &root(
            "presentation",
            &format!(
                "{masters}<p:sldIdLst>{list}</p:sldIdLst><p:sldSz cx=\"{}\" cy=\"{}\"/>\
                 <p:notesSz cx=\"6858000\" cy=\"9144000\"/>",
                (size.width * unit).round(),
                (size.height * unit).round()
            ),
        ),
    )?;
    package.relations("ppt/presentation.xml", &relations)?;
    masters_and_themes(&mut package, noted)?;
    for (at, slide) in slides.iter().enumerate() {
        write_slide(&mut package, at + 1, slide, unit, size)?;
    }
    package.finish()
}

/// The XML of a part whose outermost element is `name`.
fn root(name: &str, inside: &str) -> String {
    format!(
        "<p:{name} xmlns:p=\"{SHOW}\" xmlns:a=\"{DRAWING}\" xmlns:r=\"{RELATIONS}\">{inside}\
         </p:{name}>"
    )
}

/// The shapes of a slide, which start with one that holds them all.
fn tree(shapes: &str) -> String {
    format!(
        "<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/>\
         </p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree>"
    )
}

fn masters_and_themes(package: &mut Package, noted: bool) -> Result<(), String> {
    const COLORS: &str = "<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" \
        accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" \
        accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>";
    const WHITE: &str = "<p:bg><p:bgPr><a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill>\
        <a:effectLst/></p:bgPr></p:bg>";
    let title = "<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Title\"/><p:cNvSpPr><a:spLocks \
        noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr><p:spPr>\
        <a:xfrm><a:off x=\"838200\" y=\"365125\"/><a:ext cx=\"10515600\" cy=\"1325563\"/></a:xfrm>\
        <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/>\
        <a:lstStyle/><a:p><a:r><a:rPr/><a:t>Title</a:t></a:r></a:p></p:txBody></p:sp>";
    let kind = |name: &str| format!("officedocument.presentationml.{name}");
    let theme = "officedocument.theme";
    package.part(
        "ppt/slideMasters/slideMaster1.xml",
        &kind("slideMaster"),
        &root(
            "sldMaster",
            &format!(
                "<p:cSld>{WHITE}{}</p:cSld>{COLORS}<p:sldLayoutIdLst><p:sldLayoutId \
                 id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle>\
                 <a:lvl1pPr><a:defRPr sz=\"3600\"/></a:lvl1pPr></p:titleStyle><p:bodyStyle/>\
                 <p:otherStyle/></p:txStyles>",
                tree(title)
            ),
        ),
    )?;
    package.relations(
        "ppt/slideMasters/slideMaster1.xml",
        &[
            Relation::new("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
            Relation::new("rId2", "theme", "../theme/theme1.xml"),
        ],
    )?;
    package.part(
        "ppt/slideLayouts/slideLayout1.xml",
        &kind("slideLayout"),
        &root(
            "sldLayout",
            &format!(
                "<p:cSld name=\"Slide\">{}</p:cSld><p:clrMapOvr><a:masterClrMapping/>\
                 </p:clrMapOvr>",
                tree(title)
            ),
        )
        .replacen("<p:sldLayout ", "<p:sldLayout type=\"titleOnly\" ", 1),
    )?;
    package.relations(
        "ppt/slideLayouts/slideLayout1.xml",
        &[Relation::new(
            "rId1",
            "slideMaster",
            "../slideMasters/slideMaster1.xml",
        )],
    )?;
    package.part("ppt/theme/theme1.xml", theme, THEME)?;
    if noted {
        let shapes = note_shapes("");
        package.part(
            "ppt/notesMasters/notesMaster1.xml",
            &kind("notesMaster"),
            &root(
                "notesMaster",
                &format!("<p:cSld>{WHITE}{}</p:cSld>{COLORS}", tree(&shapes)),
            ),
        )?;
        package.relations(
            "ppt/notesMasters/notesMaster1.xml",
            &[Relation::new("rId1", "theme", "../theme/theme2.xml")],
        )?;
        package.part("ppt/theme/theme2.xml", theme, THEME)?;
    }
    Ok(())
}

/// A page of notes: the slide, and the notes under it.
fn note_shapes(notes: &str) -> String {
    let mut text = String::new();
    for line in notes.lines() {
        let _ = write!(
            text,
            "<a:p><a:r><a:rPr/><a:t>{}</a:t></a:r></a:p>",
            escaped(line)
        );
    }
    if text.is_empty() {
        text.push_str("<a:p><a:endParaRPr/></a:p>");
    }
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" \
         noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"sldImg\"/></p:nvPr>\
         </p:nvSpPr><p:spPr><a:xfrm><a:off x=\"685800\" y=\"1143000\"/><a:ext cx=\"5486400\" \
         cy=\"3086100\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>\
         </p:sp><p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes\"/><p:cNvSpPr><a:spLocks \
         noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr>\
         <p:spPr><a:xfrm><a:off x=\"685800\" y=\"4400550\"/><a:ext cx=\"5486400\" \
         cy=\"3600450\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>\
         <p:txBody><a:bodyPr/><a:lstStyle/>{text}</p:txBody></p:sp>"
    )
}

fn write_slide(
    package: &mut Package,
    number: usize,
    slide: &Slide,
    unit: f64,
    size: FrameSize,
) -> Result<(), String> {
    let part = format!("ppt/slides/slide{number}.xml");
    let behind = image::load_from_memory_with_format(&slide.picture, ImageFormat::Png)
        .map_err(|error| format!("Slide {number}: {error}"))?
        .to_rgb8();
    let picture = lighter(&slide.picture, &behind);
    let kind = if picture.is_some() { "jpeg" } else { "png" };
    let mut relations = vec![
        Relation::new("rId1", "slideLayout", "../slideLayouts/slideLayout1.xml"),
        Relation::new("rId2", "image", format!("../media/slide{number}.{kind}")),
    ];
    let fit = Fit::new(slide.size, size, unit);
    let mut shapes = write_picture(slide.words.len() + 2, fit, slide.size);
    for (at, words) in slide.words.iter().enumerate() {
        let behind = words.behind(&behind, slide.size);
        words.write(at + 2, fit, slide.size, behind, &mut relations, &mut shapes);
    }
    package.part(
        &part,
        "officedocument.presentationml.slide",
        &root(
            "sld",
            &format!(
                "<p:cSld>{}</p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>",
                tree(&shapes)
            ),
        ),
    )?;
    package.file(
        &format!("ppt/media/slide{number}.{kind}"),
        picture.as_deref().unwrap_or(&slide.picture),
    )?;
    let notes = slide.notes.trim();
    if !notes.is_empty() {
        let note = format!("ppt/notesSlides/notesSlide{number}.xml");
        relations.push(Relation::new(
            "notes",
            "notesSlide",
            format!("../notesSlides/notesSlide{number}.xml"),
        ));
        package.part(
            &note,
            "officedocument.presentationml.notesSlide",
            &root(
                "notes",
                &format!(
                    "<p:cSld>{}</p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>",
                    tree(&note_shapes(notes))
                ),
            ),
        )?;
        package.relations(
            &note,
            &[
                Relation::new("rId1", "notesMaster", "../notesMasters/notesMaster1.xml"),
                Relation::new("rId2", "slide", format!("../slides/slide{number}.xml")),
            ],
        )?;
    }
    package.relations(&part, &relations)
}

/// The picture as a JPEG, when it is a heavy one and half of it or less is enough.
fn lighter(png: &[u8], picture: &RgbImage) -> Option<Vec<u8>> {
    if png.len() < HEAVY {
        return None;
    }
    let mut out = Cursor::new(Vec::new());
    let encoder = JpegEncoder::new_with_quality(&mut out, 90);
    picture.write_with_encoder(encoder).ok()?;
    let jpeg = out.into_inner();
    (jpeg.len() * 2 < png.len()).then_some(jpeg)
}

impl Words {
    /// The color the picture has behind these words, on the whole.
    fn behind(&self, picture: &RgbImage, size: FrameSize) -> [f64; 3] {
        const LOOKS: u32 = 12;
        let sides = [
            (self.x, self.w, size.width, picture.width()),
            (self.y, self.h, size.height, picture.height()),
        ];
        let at = |(from, long, side, pixels): (f64, f64, f64, u32), step: u32| {
            let place = from + long * (f64::from(step) + 0.5) / f64::from(LOOKS);
            let pixel = place / side * f64::from(pixels);
            (pixel.max(0.0) as u32).min(pixels.saturating_sub(1))
        };
        let mut sum = [0.0; 3];
        for step in 0..LOOKS * LOOKS {
            let pixel = picture.get_pixel(at(sides[0], step % LOOKS), at(sides[1], step / LOOKS));
            for (sum, part) in sum.iter_mut().zip(pixel.0) {
                *sum += f64::from(part) / f64::from(LOOKS * LOOKS);
            }
        }
        sum
    }

    fn write(
        &self,
        id: usize,
        fit: Fit,
        size: FrameSize,
        behind: [f64; 3],
        relations: &mut Vec<Relation>,
        out: &mut String,
    ) {
        let unit = fit.unit;
        let units = |pixels: f64| (pixels * unit).round() as i64;
        // Hundredths of a point.
        let points = |pixels: f64| (pixels * unit / POINT * 100.0).round() as i64;
        let runs = self.paragraphs.iter().flat_map(|paragraph| &paragraph.runs);
        let name: String = runs.map(|run| run.text.as_str()).collect();
        let name: String = name.chars().take(40).collect();
        let (shape, place) = match self.title {
            true => (
                "<p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr>",
                "<p:nvPr><p:ph type=\"title\"/></p:nvPr>",
            ),
            false => ("<p:cNvSpPr txBox=\"1\"/>", "<p:nvPr/>"),
        };
        // Without the font of the slide a line gets longer. PowerPoint lets it, others need room.
        // Its box keeps its size, or LibreOffice draws it in around its middle.
        let (spare, wrap, fit_box) = match self.wraps {
            true => (0.0, "square", "spAutoFit"),
            false => (self.w * SPARE, "none", "noAutofit"),
        };
        let x = match self.align.as_str() {
            "center" => self.x - spare / 2.0,
            "right" => self.x - spare,
            _ => self.x,
        };
        let _ = write!(
            out,
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{}\"/>{shape}{place}</p:nvSpPr><p:spPr>\
             <a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom \
             prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr \
             wrap=\"{wrap}\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"t\"><a:{fit_box}/>\
             </a:bodyPr><a:lstStyle/>",
            escaped(&name),
            (x * unit + fit.left).round() as i64,
            (self.y * unit + fit.top).round() as i64,
            units((self.w + spare).clamp(1.0, size.width * 2.0)),
            units(self.h.clamp(1.0, size.height * 2.0)),
        );
        let align = match self.align.as_str() {
            "center" => "ctr",
            "right" => "r",
            "justify" => "just",
            _ => "l",
        };
        let line = (self.line.clamp(0.1, 10.0) * 100_000.0).round() as i64;
        for paragraph in &self.paragraphs {
            let hang = match paragraph.mark {
                Some(_) => units(self.hang),
                None => 0,
            };
            let _ = write!(
                out,
                "<a:p><a:pPr marL=\"{hang}\" indent=\"-{hang}\" algn=\"{align}\"><a:lnSpc>\
                 <a:spcPct val=\"{line}\"/></a:lnSpc><a:spcBef><a:spcPts val=\"{}\"/></a:spcBef>",
                points(paragraph.before).clamp(0, 158_400),
            );
            match &paragraph.mark {
                Some(mark) => mark.write(out),
                None => out.push_str("<a:buNone/>"),
            }
            out.push_str("</a:pPr>");
            // An empty line is as high as the text around it.
            let sizes = paragraph.runs.iter().filter(|run| !run.br);
            let mut size = sizes.map(|run| points(run.size)).next().unwrap_or(1_800);
            for run in &paragraph.runs {
                if run.br {
                    let _ = write!(out, "<a:br><a:rPr sz=\"{}\"/></a:br>", size.max(100));
                    continue;
                }
                size = points(run.size);
                out.push_str("<a:r>");
                run.look(size, points(run.spacing), behind, relations, out);
                let _ = write!(out, "<a:t>{}</a:t></a:r>", escaped(&run.text));
            }
            out.push_str("</a:p>");
        }
        if self.paragraphs.is_empty() {
            out.push_str("<a:p/>");
        }
        out.push_str("</p:txBody></p:sp>");
    }
}

impl Mark {
    fn write(&self, out: &mut String) {
        if let Some(color) = hex(&self.color) {
            let _ = write!(out, "<a:buClr><a:srgbClr val=\"{color}\"/></a:buClr>");
        }
        match (&self.sign, &self.count) {
            (Some(sign), _) => {
                let _ = write!(
                    out,
                    "<a:buFont typeface=\"Arial\"/><a:buChar char=\"{}\"/>",
                    escaped(sign)
                );
            }
            (None, Some(count)) => {
                let _ = write!(
                    out,
                    "<a:buFont typeface=\"+mj-lt\"/><a:buAutoNum type=\"{}\" startAt=\"{}\"/>",
                    escaped(count),
                    self.number.clamp(1, 32_767)
                );
            }
            (None, None) => out.push_str("<a:buNone/>"),
        }
    }
}

impl Run {
    /// Its color over what is behind it: not every program draws clear text well.
    fn color(&self, behind: [f64; 3]) -> String {
        let color = hex(&self.color).unwrap_or("000000");
        let part = |at: usize| u8::from_str_radix(&color[at * 2..at * 2 + 2], 16).unwrap_or(0);
        let alpha = self.alpha.unwrap_or(1.0).clamp(0.0, 1.0);
        (0..3)
            .map(|at| f64::from(part(at)) * alpha + behind[at] * (1.0 - alpha))
            .map(|part| format!("{:02X}", part.round() as u8))
            .collect()
    }

    fn look(
        &self,
        size: i64,
        spacing: i64,
        behind: [f64; 3],
        relations: &mut Vec<Relation>,
        out: &mut String,
    ) {
        let _ = write!(
            out,
            "<a:rPr sz=\"{}\" b=\"{}\" i=\"{}\"",
            size.clamp(100, 400_000),
            u8::from(self.bold),
            u8::from(self.italic),
        );
        if self.underline {
            out.push_str(" u=\"sng\"");
        }
        if self.strike {
            out.push_str(" strike=\"sngStrike\"");
        }
        let _ = write!(out, " spc=\"{}\"", spacing.clamp(-40_000, 40_000));
        if let Some(raised) = self.raised {
            let _ = write!(
                out,
                " baseline=\"{}\"",
                if raised { 30_000 } else { -25_000 }
            );
        }
        let font = escaped(&self.font);
        let _ = write!(
            out,
            "><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill><a:latin \
             typeface=\"{font}\"/><a:ea typeface=\"{font}\"/><a:cs typeface=\"{font}\"/>",
            self.color(behind),
        );
        if let Some(link) = &self.link {
            let known = relations.iter().find(|r| r.outside && r.target == *link);
            let id = match known {
                Some(known) => known.id.clone(),
                None => {
                    let id = format!("link{}", relations.len());
                    let mut relation = Relation::new(&id, "hyperlink", link);
                    relation.outside = true;
                    relations.push(relation);
                    id
                }
            };
            // The link keeps the color of its text.
            let _ = write!(
                out,
                "<a:hlinkClick r:id=\"{id}\"><a:extLst><a:ext \
                 uri=\"{{A12FA001-AC4F-418D-AE19-62706E023703}}\"><ahyp:hlinkClr \
                 xmlns:ahyp=\"http://schemas.microsoft.com/office/drawing/2018/hyperlinkcolor\" \
                 val=\"tx\"/></a:ext></a:extLst></a:hlinkClick>"
            );
        }
        out.push_str("</a:rPr>");
    }
}

/// `color` when it is six hexadecimal digits.
fn hex(color: &str) -> Option<&str> {
    (color.len() == 6 && color.bytes().all(|b| b.is_ascii_hexdigit())).then_some(color)
}

#[cfg(test)]
mod tests {
    use super::super::package::part_of;
    use super::*;
    use crate::models::canvas::deck::SIZE;

    fn slide(words: &str, notes: &str) -> Slide {
        let mut picture = Cursor::new(Vec::new());
        RgbImage::from_pixel(192, 108, image::Rgb([0, 0, 100]))
            .write_to(&mut picture, ImageFormat::Png)
            .unwrap();
        Slide {
            size: SIZE,
            picture: picture.into_inner(),
            words: serde_json::from_str(words).unwrap(),
            notes: notes.to_owned(),
        }
    }

    fn has(xml: &str, all: &[&str]) {
        for one in all {
            assert!(xml.contains(one), "{one}\n{xml}");
        }
    }

    // Failure cases: the words of a slide can only be looked at, they lie beside their place, or
    // the speaker's notes are lost.
    #[test]
    fn a_slide_arrives_as_its_picture_with_words_to_write_in() {
        let words = r#"[
            {"x":192,"y":96,"w":960,"h":120,"align":"center","line":1,"title":true,
             "paragraphs":[{"runs":[{"text":"Kế hoạch & việc","size":72,"font":"Arial",
             "color":"ff0000","bold":true,"spacing":-2}]}]},
            {"x":0,"y":480,"w":500,"h":80,"hang":30,"wraps":true,"align":"left","line":1.25,
             "paragraphs":[
               {"mark":{"color":"ea580c","sign":"•"},"runs":[{"text":"a","size":30},{"br":true},
                 {"text":"b","size":30,"link":"https://a.b/?c&d"}]},
               {"mark":{"color":"ea580c","count":"arabicPeriod","number":4},"before":12,
                "runs":[{"text":"c","size":30,"color":"ffffff","alpha":0.5}]}]}]"#;
        let file = presentation(
            SIZE,
            &[slide(words, " Chào <mọi> người.\nHết. "), slide("[]", "")],
        );
        let file = file.unwrap();
        has(
            &part_of(&file, "ppt/presentation.xml"),
            &[
                "<p:sldSz cx=\"12192000\" cy=\"6858000\"/>",
                "r:id=\"slide2\"",
            ],
        );
        has(
            &part_of(&file, "ppt/slides/slide1.xml"),
            &[
                // Quick Look mixes up the backgrounds of slides, not their pictures.
                "<p:grpSpPr/><p:pic><p:nvPicPr><p:cNvPr id=\"4\" name=\"Background\">",
                "<a:blip r:embed=\"rId2\"/>",
                "<a:off x=\"0\" y=\"0\"/><a:ext cx=\"12192000\" cy=\"6858000\"/>",
                "<p:ph type=\"title\"/>",
                "<a:off x=\"457200\" y=\"609600\"/><a:ext cx=\"7620000\" cy=\"762000\"/>",
                "algn=\"ctr\"",
                "sz=\"3600\" b=\"1\" i=\"0\" spc=\"-100\"",
                "<a:t>Kế hoạch &amp; việc</a:t>",
                "wrap=\"none\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"t\"><a:noAutofit/>",
                "wrap=\"square\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"t\"><a:spAutoFit/>",
                "<a:buChar char=\"•\"/>",
                "<a:buAutoNum type=\"arabicPeriod\" startAt=\"4\"/>",
                "<a:spcPts val=\"600\"/>",
                "<a:spcPct val=\"125000\"/>",
                "<a:br><a:rPr sz=\"1500\"/></a:br>",
                // Half white over the dark blue of the picture.
                "<a:srgbClr val=\"8080B1\"/>",
                "<a:hlinkClick r:id=\"link2\">",
            ],
        );
        has(
            &part_of(&file, "ppt/slides/_rels/slide1.xml.rels"),
            &[
                "Id=\"link2\"",
                "Target=\"https://a.b/?c&amp;d\" TargetMode=\"External\"",
                "Target=\"../notesSlides/notesSlide1.xml\"",
            ],
        );
        has(
            &part_of(&file, "ppt/notesSlides/notesSlide1.xml"),
            &["<a:t>Chào &lt;mọi&gt; người.</a:t>", "<a:t>Hết.</a:t>"],
        );
        let second = part_of(&file, "ppt/slides/_rels/slide2.xml.rels");
        assert!(!second.contains("notes"), "{second}");
    }

    // Failure case: a drawing of another size is pulled out of shape, its words beside their place.
    #[test]
    fn a_drawing_of_another_size_lies_in_the_middle() {
        let words = r#"[{"x":0,"y":100,"w":200,"h":50,"line":1,
            "paragraphs":[{"runs":[{"text":"a","size":40}]}]}]"#;
        let square = Slide {
            size: FrameSize {
                width: 540.0,
                height: 540.0,
            },
            ..slide(words, "")
        };
        let xml = part_of(
            &presentation(SIZE, &[square]).unwrap(),
            "ppt/slides/slide1.xml",
        );
        has(
            &xml,
            &[
                "<a:off x=\"2667000\" y=\"0\"/><a:ext cx=\"6858000\" cy=\"6858000\"/>",
                "<a:off x=\"2667000\" y=\"1270000\"/><a:ext cx=\"3175000\" cy=\"635000\"/>",
                "sz=\"4000\"",
            ],
        );
    }

    #[test]
    fn an_upright_deck_keeps_its_shape_and_a_photo_is_not_kept_as_a_drawing() {
        let size = FrameSize {
            width: 1080.0,
            height: 1920.0,
        };
        let file = presentation(size, &[slide("[]", "")]).unwrap();
        let list = part_of(&file, "ppt/presentation.xml");
        has(&list, &["<p:sldSz cx=\"6858000\" cy=\"12192000\"/>"]);
        assert!(!list.contains("notesMaster"));

        let mut seed = 7_u32;
        let photo = RgbImage::from_fn(1_200, 900, |x, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = (seed >> 28) as u8;
            image::Rgb([(x / 5) as u8 + grain, 90 + grain, 160 + grain / 2])
        });
        let mut png = Cursor::new(Vec::new());
        photo.write_to(&mut png, ImageFormat::Png).unwrap();
        let png = png.into_inner();
        assert!(lighter(&png, &photo).is_some_and(|jpeg| jpeg.len() * 2 < png.len()));
        assert!(lighter(&png[..HEAVY / 2], &photo).is_none());
    }
}
