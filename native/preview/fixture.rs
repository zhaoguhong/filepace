use std::fmt::Write;

// Construct two valid PDF pages with distinct colors and orientations. Keeping
// the byte offsets explicit exercises the real system renderers on both OSes.
pub(crate) fn pdf_fixture() -> Vec<u8> {
    pages("1 0 0 rg 0 150 200 150 re f")
}

#[cfg(feature = "ui-smoke")]
pub(crate) fn guide() -> Vec<u8> {
    pages(concat!(
        "0.94 0.95 0.95 rg 0 0 200 300 re f ",
        "0.04 0.20 0.28 rg 0 115 200 185 re f ",
        "0.83 0.95 0.93 rg BT /F 7 Tf 16 274 Td (FIELD NOTES    /    VOL. 03) Tj ET ",
        "1 1 1 rg BT /F 24 Tf 15 231 Td (Lake Studies) Tj ET ",
        "0.75 0.93 0.92 rg 0 123 m 60 184 l 102 140 l 175 212 l 200 188 l 200 115 l 0 115 l f ",
        "0.16 0.50 0.55 rg 0 153 m 40 166 l 124 131 l 175 161 l 200 154 l 200 115 l 0 115 l f ",
        "0.10 0.30 0.38 rg 0 130 m 38 144 l 135 122 l 200 141 l 200 115 l 0 115 l f ",
        "0.04 0.20 0.28 rg BT /F 12 Tf 16 88 Td (A winter palette) Tj ET ",
        "16 42 40 30 re f 0.16 0.50 0.55 rg 58 42 40 30 re f ",
        "0.75 0.93 0.92 rg 100 42 40 30 re f 0.96 0.61 0.31 rg 142 42 40 30 re f ",
        "0.04 0.20 0.28 rg BT /F 6 Tf 16 17 Td (01    /    REFERENCE COLORS) Tj ET ",
    ))
}

fn pages(first: &str) -> Vec<u8> {
    fn stream(contents: &str) -> String {
        format!(
            "<< /Length {} >>\nstream\n{contents}\nendstream",
            contents.len()
        )
    }
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Contents 5 0 R /Resources << /Font << /F << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Rotate 90 /Contents 6 0 R /Resources << >> >>".into(),
        stream(first),
        stream("0 0 1 rg 0 0 200 300 re f"),
    ];
    let mut text = String::from("%PDF-1.4\n");
    let mut index = String::from("xref\n0 7\n0000000000 65535 f \n");
    for (i, object) in objects.iter().enumerate() {
        writeln!(index, "{:010} 00000 n ", text.len()).unwrap();
        writeln!(text, "{} 0 obj\n{object}\nendobj", i + 1).unwrap();
    }
    let start = text.len();
    writeln!(
        text,
        "{index}trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    text.into_bytes()
}

// Small OOXML fixtures shared by parser tests and the native window check.
pub(crate) fn zipped(path: &std::path::Path, members: &[(&str, &str)]) {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, xml) in members {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

pub(crate) fn documents(dir: &std::path::Path) {
    zipped(
        &dir.join("拍摄计划.docx"),
        &[
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
            ),
            (
                "word/document.xml",
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:p><w:r><w:rPr><w:b/><w:sz w:val="36"/></w:rPr><w:t>冬季拍摄计划</w:t></w:r></w:p>
        <w:p/><w:p><w:r><w:t>日出前半小时到达山口，先拍远山和晨雾。</w:t></w:r></w:p>
        <w:p><w:r><w:t>第二组沿湖岸取景，</w:t></w:r><w:r><w:t>保留水面倒影。</w:t></w:r></w:p>
        <w:p/><w:p><w:r><w:t>交付：横版、竖版各三张，另附一份选片清单。</w:t></w:r></w:p>
        </w:body></w:document>"#,
            ),
        ],
    );
    zipped(
        &dir.join("预算.xlsx"),
        &[
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="urn:rel"><sheets><sheet name="拍摄费用" r:id="r2"/><sheet name="归档" state="hidden" r:id="r3"/><sheet name="设备" r:id="r1"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/><Relationship Id="r2" Target="/xl/worksheets/sheet2.xml"/><Relationship Id="r3" Target="worksheets/sheet3.xml"/></Relationships>"#,
            ),
            (
                "xl/sharedStrings.xml",
                r#"<sst><si><t>项目</t></si><si><t>金额</t></si><si><r><t>交通</t></r><r><t>费</t></r></si></sst>"#,
            ),
            (
                "xl/worksheets/sheet2.xml",
                r#"<worksheet><sheetData>
        <row><c t="s"><v>0</v></c><c t="s"><v>1</v></c><c t="inlineStr"><is><t>备注</t></is></c></row>
        <row><c t="s"><v>2</v></c><c><v>1200</v></c><c t="inlineStr"><is><t>往返</t></is></c></row>
        <row><c t="inlineStr"><is><t>住宿</t></is></c><c><v>750</v></c></row>
        <row><c t="inlineStr"><is><t>合计</t></is></c><c><f>SUM(B2:B3)</f><v>1950</v></c></row>
        </sheetData></worksheet>"#,
            ),
            (
                "xl/worksheets/sheet1.xml",
                r#"<worksheet><row><c r="A1" t="inlineStr"><is><t>三脚架</t></is></c><c r="C1"><v>2</v></c></row></worksheet>"#,
            ),
        ],
    );
    zipped(
        &dir.join("行程.pptx"),
        &[
            (
                "ppt/presentation.xml",
                r#"<p:presentation xmlns:p="urn:p" xmlns:r="urn:r"><p:sldIdLst><p:sldId id="256" r:id="r2"/><p:sldId id="257" r:id="r1"/></p:sldIdLst></p:presentation>"#,
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                r#"<Relationships><Relationship Id="r1" Target="slides/slide1.xml"/><Relationship Id="r2" Target="slides/slide2.xml"/></Relationships>"#,
            ),
            (
                "ppt/slides/slide1.xml",
                r#"<sld xmlns:a="urn:a"><a:p><a:r><a:t>湖畔日落</a:t></a:r></a:p></sld>"#,
            ),
            (
                "ppt/slides/slide2.xml",
                r#"<sld xmlns:a="urn:a"><a:p><a:r><a:t>山间晨雾</a:t></a:r></a:p></sld>"#,
            ),
        ],
    );
}
