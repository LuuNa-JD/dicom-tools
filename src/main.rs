use std::{env, fs::File, io::BufReader, path::Path};
use walkdir::WalkDir;
use dicom_dictionary_std::tags;
use dicom_object::{open_file, InMemDicomObject};
use dicom_transfer_syntax_registry::entries::{
    EXPLICIT_VR_LITTLE_ENDIAN, IMPLICIT_VR_LITTLE_ENDIAN,
};

fn open_any_dicom(p: &Path) -> Result<(InMemDicomObject, String), Box<dyn std::error::Error>> {
    // 1) Essayer fichier Part 10 (avec File Meta)
    if let Ok(file_obj) = open_file(p) {
        let ts_uid = file_obj.meta().transfer_syntax().to_string();
        return Ok((file_obj.into_inner(), ts_uid));
    }
    // 2) Fallback: dataset brut (sans File Meta) en Explicit VR Little Endian
    let f = File::open(p)?;
    let mut r = BufReader::new(f);
    if let Ok(obj) = InMemDicomObject::read_dataset_with_ts(&mut r, &EXPLICIT_VR_LITTLE_ENDIAN.erased()) {
        return Ok((obj, "1.2.840.10008.1.2.1".to_string())); // Explicit VR Little Endian
    }
    // 3) Second fallback: Implicit VR Little Endian
    let f = File::open(p)?;
    let mut r = BufReader::new(f);
    if let Ok(obj) = InMemDicomObject::read_dataset_with_ts(&mut r, &IMPLICIT_VR_LITTLE_ENDIAN.erased()) {
        return Ok((obj, "1.2.840.10008.1.2".to_string())); // Implicit VR Little Endian
    }
    Err("Impossible d'ouvrir comme DICOM (Part10 ni dataset brut)".into())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let binding = env::args().nth(1).expect("Usage: dicom-tools <folder>");
    let dir = Path::new(&binding);
    if !dir.is_dir() {
        eprintln!("Le chemin n'est pas un dossier: {}", dir.display());
        std::process::exit(1);
    }

    let csv_path = dir.join("series_summary.csv");
    let mut wtr = csv::Writer::from_writer(File::create(&csv_path)?);
    wtr.write_record(&[
        "path","series_uid","sop_uid","modality",
        "rows","cols","pixel_spacing","slice_thickness",
        "image_position_patient","image_orientation_patient",
        "rescale_slope","rescale_intercept","transfer_syntax_uid"
    ])?;

    let mut total = 0usize;
    let mut ok = 0usize;
    let mut skipped = 0usize;
    let mut logged = 0usize;

    for entry in WalkDir::new(dir).into_iter().filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_file() { continue; }
        total += 1;

        match open_any_dicom(p) {
            Ok((obj, ts_uid)) => {
                let get_s = |t| obj.element(t).ok().and_then(|e| e.to_str().ok()).unwrap_or(std::borrow::Cow::Borrowed("")).to_string();
                let get_i = |t| obj.element(t).ok().and_then(|e| e.to_int::<u32>().ok()).unwrap_or(0).to_string();
                let series_uid   = get_s(tags::SERIES_INSTANCE_UID);
                let sop_uid      = get_s(tags::SOP_INSTANCE_UID);
                let modality     = get_s(tags::MODALITY);
                let rows         = get_i(tags::ROWS);
                let cols         = get_i(tags::COLUMNS);
                if rows == "0" || cols == "0" {
                    if logged < 10 { eprintln!("⨯ Ignoré (pas d'image Rows/Cols): {}", p.display()); logged += 1; }
                    skipped += 1; continue;
                }
                let pixel_spacing= get_s(tags::PIXEL_SPACING);
                let slice_thick  = get_s(tags::SLICE_THICKNESS);
                let ipp          = get_s(tags::IMAGE_POSITION_PATIENT);
                let iop          = get_s(tags::IMAGE_ORIENTATION_PATIENT);
                let slope        = get_s(tags::RESCALE_SLOPE);
                let intercept    = get_s(tags::RESCALE_INTERCEPT);

                wtr.write_record(&[
                    p.display().to_string(), series_uid, sop_uid, modality,
                    rows, cols, pixel_spacing, slice_thick,
                    ipp, iop, slope, intercept, ts_uid
                ])?;
                ok += 1;
            }
            Err(e) => {
                skipped += 1;
                if logged < 10 {
                    eprintln!("⨯ Ignoré: {} → {}", p.display(), e);
                    logged += 1;
                }
            }
        }
    }

    wtr.flush()?;
    eprintln!("Terminé. Fichiers vus: {} | DICOM OK: {} | Ignorés: {}", total, ok, skipped);
    eprintln!("OK → {}", csv_path.display());
    Ok(())
}
