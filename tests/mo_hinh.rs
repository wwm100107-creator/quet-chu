//! Mở mô hình soi chữ thật và đọc một dòng của trang mẫu. Cần engine và mô hình (2 GB) nên không chạy mặc định:
//! `cargo test --release --test mo_hinh -- --ignored`
use quetchu::chandra::{LINE, Reader};
use quetchu::ocr::Engine;
use std::sync::atomic::AtomicBool;

#[test]
#[ignore = "cần tải mô hình"]
fn the_line_model_reads_one_line_of_the_sample() {
    let e = Engine::locate().unwrap();
    let im = image::open("tests/mau/trang.jpg").unwrap().to_luma8();
    // Dòng "1.1. Vì sao ảnh chụp khó đọc".
    let line = image::imageops::crop_imm(&im, 225, 370, 450, 62).to_image();
    let go = AtomicBool::new(false);
    for cpu in [false, true] {
        let t = std::time::Instant::now();
        let r = Reader::start(&e, &LINE, cpu, &go).unwrap();
        println!("cpu {cpu}: mở mô hình {:.1} giây", t.elapsed().as_secs_f32());
        let t = std::time::Instant::now();
        let s: String = r.line(&line, &go).unwrap().iter().map(|l| l.0).collect();
        println!("đọc một dòng {:.1} giây: {s}", t.elapsed().as_secs_f32());
        assert_eq!(s.trim(), "1.1. Vì sao ảnh chụp khó đọc");
    }
}
