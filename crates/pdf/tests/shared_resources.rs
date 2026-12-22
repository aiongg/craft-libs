//! Forms, tiling patterns, Type 3 glyphs and soft masks that name the `/Resources` object they were
//! reached through (craft-libs #10722), and ones that lead back to themselves.
#![cfg(feature = "raster")]

use craft_pdf::{
    open_slice,
    raster::{self, Options, RenderCache},
};

/// Object 10 has the page's resources, also those of the art drawn from it.
const SHARED: &str = "10 0 R";
/// Object 11 has the same entries.
const OWN: &str = "11 0 R";

fn stream(entries: &str, content: &str) -> String {
    format!("<< {entries} /Length {} >> stream\n{content}\nendstream", content.len())
}

fn form(resources: &str, content: &str) -> String {
    stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 40 40] /Resources {resources}"), content)
}

fn group(resources: &str, content: &str) -> String {
    stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 40 40] /Group << /S /Transparency /CS /DeviceGray >> /Resources {resources}"), content)
}

fn pattern(resources: &str, content: &str) -> String {
    stream(&format!("/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources {resources}"), content)
}

fn type3(resources: &str) -> String {
    format!(
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a 8 0 R >> \
         /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [1000] /Resources {resources} >>"
    )
}

/// A 40 by 40 point page that draws `content`, with `objects` by number. The resources name forms
/// `/A` (5) and `/B` (6), pattern `/P` (7), Type 3 font `/T` (9), the color space `/Blue`, and the
/// graphics states `/Half` and `/Mask`, a luminosity mask of group 12.
fn page(content: &str, objects: &[(usize, String)]) -> Vec<u8> {
    let resources = "<< /XObject << /A 5 0 R /B 6 0 R >> /Pattern << /P 7 0 R >> /Font << /T 9 0 R >> \
         /ColorSpace << /Blue [/Separation /Blue /DeviceRGB << /FunctionType 2 /Domain [0 1] /C0 [1 1 1] /C1 [0 0 1] /N 1 >>] >> \
         /ExtGState << /Half << /ca 0.5 >> /Mask << /SMask << /Type /Mask /S /Luminosity /G 12 0 R >> >> >> >>";
    let mut out =
        String::from("%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n");
    out += &format!("3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 40 40] /Contents 4 0 R /Resources {SHARED} >> endobj\n");
    out += &format!("4 0 obj {} endobj\n10 0 obj {resources} endobj\n11 0 obj {resources} endobj\n", stream("", content));
    for (id, body) in objects {
        out += &format!("{id} 0 obj {body} endobj\n");
    }
    (out + "trailer << /Root 1 0 R >>\n%%EOF").into_bytes()
}

fn render(pdf: &[u8]) -> Vec<u8> {
    let doc = open_slice(pdf, None).unwrap();
    let options = Options { background: [255; 4], ..Options::default() };
    raster::render(&doc.pages()[0], &RenderCache::new(), &Default::default(), &options).unwrap().bytes().to_vec()
}

fn at(pixels: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (y * 40 + x) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

const BLUE: &str = "/Blue cs 1 scn 0 0 40 40 re f";

/// Art drawn with the page's own resource object looks as with an object of its own that has the
/// same entries, and is blue in the middle.
#[test]
fn art_that_shares_the_pages_resources_is_drawn_with_them() {
    type Objects<'a> = &'a dyn Fn(&str) -> Vec<(usize, String)>;
    let cases: [(&str, &str, Objects<'_>); 7] = [
        ("a form", "/A Do", &|r| vec![(5, form(r, BLUE))]),
        ("a form in a form", "/A Do", &|r| vec![(5, form(r, "/B Do")), (6, form(r, BLUE))]),
        ("a form in a form of its own resources", "/A Do", &|r| vec![(5, form(OWN, "/B Do")), (6, form(r, BLUE))]),
        ("a tiling pattern", "/Pattern cs /P scn 0 0 40 40 re f", &|r| vec![(7, pattern(r, "/Blue cs 1 scn 0 0 10 10 re f"))]),
        ("a Type 3 glyph", "BT /T 40 Tf 0 0 Td (a) Tj ET", &|r| vec![(9, type3(r)), (8, stream("", "1000 0 d0 /Blue cs 1 scn 0 0 1000 1000 re f"))]),
        ("a soft mask", "/Mask gs 0 0 1 rg 0 0 40 40 re f", &|r| vec![(12, group(r, "/B Do")), (6, form(r, "1 g 0 0 40 40 re f"))]),
        ("a form's opacity", "/A Do /A Do /A Do /A Do", &|r| vec![(5, form(r, "/Half gs 0 0 1 rg 0 0 40 40 re f"))]),
    ];
    for (name, content, objects) in cases {
        let shared = render(&page(content, &objects(SHARED)));
        assert_eq!(shared, render(&page(content, &objects(OWN))), "{name}");
        let [r, _, b] = at(&shared, 20, 20);
        assert!(r < 40 && b > 200, "{name}: {:?}", at(&shared, 20, 20));
    }
}

/// The same for one category that the page and the form share, inside dictionaries of their own.
#[test]
fn a_form_that_shares_a_category_of_the_pages_resources_has_it() {
    let names = || "<< /A 5 0 R /B 6 0 R >>".to_string();
    let [shared, own] = ["13 0 R", "14 0 R"].map(|category| {
        let objects = [(5, form(&format!("<< /XObject {category} >>"), "/B Do")), (6, form(OWN, BLUE)), (13, names()), (14, names())];
        let pdf = String::from_utf8(page("/A Do", &objects)).unwrap();
        render(pdf.replace("/XObject << /A 5 0 R /B 6 0 R >>", "/XObject 13 0 R").as_bytes())
    });
    assert_eq!(shared, own);
    assert!(at(&shared, 20, 20)[0] < 40, "{:?}", at(&shared, 20, 20));
}

/// Art that names itself is drawn once: as if it named something that isn't there.
#[test]
fn art_that_draws_itself_is_drawn_once() {
    let square = "0 0 1 rg 0 0 40 40 re f";
    for resources in [SHARED, OWN, "<< /XObject 13 0 R /Pattern 14 0 R /Font 15 0 R /ExtGState 16 0 R >>"] {
        let categories = [
            (13, "<< /A 5 0 R /B 6 0 R >>".to_string()),
            (14, "<< /P 7 0 R >>".into()),
            (15, "<< /T 9 0 R >>".into()),
            (16, "<< /Mask << /SMask << /Type /Mask /S /Luminosity /G 12 0 R >> >> >>".into()),
        ];
        // The page's content, the name of the art, and how it names itself.
        type Make<'a> = &'a dyn Fn(&str) -> Vec<(usize, String)>;
        let cases: [(&str, &str, &str, &str, Make<'_>); 5] = [
            ("a form", "/A Do", "/A ", "q 0.5 0 0 0.5 20 0 cm /A Do Q", &|own| vec![(5, form(resources, &format!("0 0 1 rg 0 0 20 40 re f {own}")))]),
            ("two forms", "/A Do", "/A ", "q 0.5 0 0 0.5 20 0 cm /A Do Q", &|own| {
                vec![(5, form(resources, "0 0 1 rg 0 0 20 40 re f /B Do")), (6, form(resources, own))]
            }),
            ("a pattern", "/Pattern cs /P scn 0 0 40 40 re f", "/P ", "/Pattern cs /P scn 5 0 5 10 re f", &|own| {
                vec![(7, pattern(resources, &format!("0 0 1 rg 0 0 5 5 re f {own}")))]
            }),
            ("a glyph", "BT /T 40 Tf 0 0 Td (a) Tj ET", "/T ", "BT /T 500 Tf 500 0 Td (a) Tj ET", &|own| {
                vec![(9, type3(resources)), (8, stream(&format!("/Resources {resources}"), &format!("1000 0 d0 0 0 1 rg 0 0 500 1000 re f {own}")))]
            }),
            ("a soft mask", "/Mask gs 0 0 1 rg 0 0 40 40 re f", "/Mask ", "/Mask gs", &|own| {
                vec![(12, group(resources, &format!("1 g 0 0 20 40 re f {own} 0.5 g 20 0 20 40 re f")))]
            }),
        ];
        for (name, content, itself, own, objects) in cases {
            let [with, without] = [own.to_string(), own.replace(itself, "/Missing ")].map(|own| {
                let mut objects = objects(&own);
                objects.extend(categories.clone());
                render(&page(content, &objects))
            });
            assert_eq!(with, without, "{name}, {resources}");
            assert!(with.as_chunks::<4>().0.iter().any(|p| p[0] < 40 && p[2] > 200), "{name}, {resources}: it draws nothing");
        }
    }
    // A resource object that is a reference to itself.
    let pdf = page(&format!("{square} /A Do"), &[(5, form("18 0 R", "/A Do /Blue cs 1 scn")), (18, "18 0 R".into())]);
    assert_eq!(at(&render(&pdf), 20, 20), [0, 0, 255]);
}

/// A form that names itself is refused before it is decoded, so naming itself often costs nothing.
/// Its stream has a filter: decoding it for every name would take a minute or more.
#[test]
fn a_form_that_names_itself_often_is_decoded_once() {
    for resources in [SHARED, OWN] {
        let content = format!("0 0 1 rg 0 0 40 40 re f {}", "/A Do ".repeat(20_000));
        let hex: String = content.bytes().map(|b| format!("{b:02x}")).chain([">".to_string()]).collect();
        let body = stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 40 40] /Resources {resources} /Filter /ASCIIHexDecode"), &hex);
        assert_eq!(at(&render(&page("/A Do", &[(5, body)])), 20, 20), [0, 0, 255]);
    }
}

/// Forms nested past every limit, all with one resource object.
#[test]
fn deeply_nested_forms_that_share_resources_end() {
    const DEEP: usize = 3000;
    let names: String = (0..DEEP).map(|i| format!("/F{i} {} 0 R ", 100 + i)).collect();
    let mut objects: Vec<(usize, String)> = (0..DEEP).map(|i| (100 + i, form("20 0 R", &format!("/F{} Do", i + 1)))).collect();
    objects.push((20, format!("<< /XObject << {names} >> >>")));
    objects.push((5, form("20 0 R", "/F0 Do 0 0 1 rg 0 0 40 40 re f")));
    assert_eq!(at(&render(&page("/A Do", &objects)), 20, 20), [0, 0, 255]);
}
