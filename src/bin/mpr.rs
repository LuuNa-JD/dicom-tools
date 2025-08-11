use std::path::Path;
use volume_core::{scan_series, build_volume, mpr_slice, View};
use image::{ImageBuffer, Luma};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::args().nth(1).expect("Usage: mpr <folder_with_one_series>");
    let dir = Path::new(&dir);

    let (slices, meta) = scan_series(dir)?;
    eprintln!(
      "Série: {} | dims = {}x{}x{} | spacing (mm) = {:.3} x {:.3} x {:.3}",
      meta.series_uid, meta.cols, meta.rows, meta.nslices,
      meta.spacing.0, meta.spacing.1, meta.spacing.2
    );

    let vol = build_volume(&slices)?;

    // milieu par défaut
    let (ax, (w,h)) = mpr_slice(&vol, meta.rows, meta.cols, meta.nslices, View::Axial, meta.nslices/2, 40.0, 400.0);
    ImageBuffer::<Luma<u8>, _>::from_raw(w as u32, h as u32, ax).unwrap().save(dir.join("mpr_axial.png"))?;

    let (sg, (w,h)) = mpr_slice(&vol, meta.rows, meta.cols, meta.nslices, View::Sagittal, meta.cols/2, 40.0, 400.0);
    ImageBuffer::<Luma<u8>, _>::from_raw(w as u32, h as u32, sg).unwrap().save(dir.join("mpr_sagittal.png"))?;

    let (co, (w,h)) = mpr_slice(&vol, meta.rows, meta.cols, meta.nslices, View::Coronal, meta.rows/2, 40.0, 400.0);
    ImageBuffer::<Luma<u8>, _>::from_raw(w as u32, h as u32, co).unwrap().save(dir.join("mpr_coronal.png"))?;

    eprintln!("PNG écrits dans {}", dir.display());
    Ok(())
}
