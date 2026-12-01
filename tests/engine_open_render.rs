#[test]
fn opens_pdf_and_reads_page_count() {
    let doc = pdfmate::engine::doc::PdfDoc::open("tests/fixtures/small.pdf", None).unwrap();
    assert!(doc.page_count() >= 1);
}

#[test]
fn renders_page_to_rgba() {
    let doc = pdfmate::engine::doc::PdfDoc::open("tests/fixtures/small.pdf", None).unwrap();
    let page = doc.render_page(0, 100, 1.0, 0, None).unwrap();
    assert!(page.width > 0);
    assert!(page.height > 0);
    assert_eq!(page.rgba.len(), (page.width * page.height * 4) as usize);
}
