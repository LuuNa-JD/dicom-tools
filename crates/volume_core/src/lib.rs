use std::{fs::File, io::BufReader, path::{Path, PathBuf}};
use walkdir::WalkDir;
use dicom_object::{open_file, InMemDicomObject};
use dicom_dictionary_std::tags;
use dicom_transfer_syntax_registry::entries::{
    EXPLICIT_VR_LITTLE_ENDIAN, IMPLICIT_VR_LITTLE_ENDIAN,
};

#[derive(Clone, Debug)]
pub struct SliceMeta {
    pub path: PathBuf,
    pub z: f64,
    pub rows: usize,
    pub cols: usize,
    pub slope: f32,
    pub intercept: f32,
    pub wc: f32,
    pub ww: f32,
    pub pixrep_signed: bool,
}

#[derive(Clone, Debug)]
pub struct VolumeMeta {
    pub series_uid: String,
    pub rows: usize,
    pub cols: usize,
    pub nslices: usize,
    pub spacing: (f32, f32, f32), // (dx, dy, dz) en mm
}

pub enum View { Axial, Sagittal, Coronal }

fn parse_f32_list(s: &str) -> Vec<f32> {
    s.split('\\').filter_map(|x| x.trim().parse::<f32>().ok()).collect()
}

fn open_any_dicom(p: &Path) -> Result<(InMemDicomObject, String), Box<dyn std::error::Error>> {
    if let Ok(file_obj) = open_file(p) {
        let ts_uid = file_obj.meta().transfer_syntax().to_string();
        return Ok((file_obj.into_inner(), ts_uid));
    }
    let f = File::open(p)?;
    let mut r = BufReader::new(f);
    if let Ok(obj) = InMemDicomObject::read_dataset_with_ts(&mut r, &EXPLICIT_VR_LITTLE_ENDIAN.erased()) {
        return Ok((obj, "1.2.840.10008.1.2.1".to_string()));
    }
    let f = File::open(p)?;
    let mut r = BufReader::new(f);
    if let Ok(obj) = InMemDicomObject::read_dataset_with_ts(&mut r, &IMPLICIT_VR_LITTLE_ENDIAN.erased()) {
        return Ok((obj, "1.2.840.10008.1.2".to_string()));
    }
    Err("Impossible d'ouvrir comme DICOM".into())
}

/// Scanne un dossier et retourne les métadonnées des coupes **de la première série** rencontrée.
pub fn scan_series(dir: &Path) -> Result<(Vec<SliceMeta>, VolumeMeta), Box<dyn std::error::Error>> {
    let mut slices: Vec<SliceMeta> = Vec::new();
    let mut series_uid: Option<String> = None;
    let mut pixel_spacing: (f32, f32) = (1.0, 1.0);
    let mut dz_hint: Option<f32> = None;
    let mut iop: [f32; 6] = [1.0,0.0,0.0, 0.0,1.0,0.0];

    for entry in WalkDir::new(dir).into_iter().filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_file() { continue; }
        let (obj, _ts) = match open_any_dicom(p) { Ok(v) => v, Err(_) => continue };

        let rows: usize = obj.element(tags::ROWS).ok()
            .and_then(|e| e.to_int::<u16>().ok()).unwrap_or(0) as usize;
        let cols: usize = obj.element(tags::COLUMNS).ok()
            .and_then(|e| e.to_int::<u16>().ok()).unwrap_or(0) as usize;
        if rows == 0 || cols == 0 { continue; }

        let s_uid = obj.element(tags::SERIES_INSTANCE_UID).ok()
            .and_then(|e| e.to_str().ok()).unwrap_or(std::borrow::Cow::Borrowed("")).to_string();
        if series_uid.is_none() { series_uid = Some(s_uid.clone()); }
        if series_uid.as_deref() != Some(&s_uid) { continue; }

        if let Ok(e) = obj.element(tags::IMAGE_ORIENTATION_PATIENT) {
            if let Ok(s) = e.to_str() {
                let v = parse_f32_list(&s);
                if v.len() == 6 { iop.copy_from_slice(&[v[0],v[1],v[2], v[3],v[4],v[5]]); }
            }
        }

        let ipp_z = {
            let ipp_v = obj.element(tags::IMAGE_POSITION_PATIENT).ok()
                .and_then(|e| e.to_str().ok()).map(|s| parse_f32_list(&s))
                .unwrap_or_default();
            if ipp_v.len() == 3 {
                let r = [iop[0], iop[1], iop[2]];
                let c = [iop[3], iop[4], iop[5]];
                let n = [ r[1]*c[2]-r[2]*c[1], r[2]*c[0]-r[0]*c[2], r[0]*c[1]-r[1]*c[0] ];
                (ipp_v[0]*n[0] + ipp_v[1]*n[1] + ipp_v[2]*n[2]) as f64
            } else { 0.0 }
        };

        if let Ok(e) = obj.element(tags::PIXEL_SPACING) {
            if let Ok(s) = e.to_str() {
                let v = parse_f32_list(&s);
                if v.len() >= 2 { pixel_spacing = (v[1], v[0]); } // (dx,dy)
            }
        }
        if let Ok(e) = obj.element(tags::SLICE_THICKNESS) {
            if let Ok(s) = e.to_str() { if let Ok(v) = s.parse::<f32>() { dz_hint = Some(v); } }
        }

        let slope: f32 = obj.element(tags::RESCALE_SLOPE).ok()
            .and_then(|e| e.to_str().ok()).and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let intercept: f32 = obj.element(tags::RESCALE_INTERCEPT).ok()
            .and_then(|e| e.to_str().ok()).and_then(|s| s.parse().ok()).unwrap_or(0.0);

        let wc: f32 = obj.element(tags::WINDOW_CENTER).ok()
            .and_then(|e| e.to_str().ok()).map(|s| parse_f32_list(&s))
            .and_then(|v| v.get(0).copied()).unwrap_or(40.0);
        let ww: f32 = obj.element(tags::WINDOW_WIDTH).ok()
            .and_then(|e| e.to_str().ok()).map(|s| parse_f32_list(&s))
            .and_then(|v| v.get(0).copied()).unwrap_or(400.0);

        let pixrep_signed = obj.element(tags::PIXEL_REPRESENTATION).ok()
            .and_then(|e| e.to_int::<u16>().ok()).unwrap_or(0) == 1;

        slices.push(SliceMeta { path: p.to_path_buf(), z: ipp_z, rows, cols, slope, intercept, wc, ww, pixrep_signed });
    }

    if slices.is_empty() { return Err("Aucune image lisible trouvée".into()); }
    slices.sort_by(|a,b| a.z.partial_cmp(&b.z).unwrap());

    let rows = slices[0].rows; let cols = slices[0].cols; let nslices = slices.len();
    let dz = if nslices >= 2 {
        ((slices[1].z - slices[0].z).abs() as f32).max(dz_hint.unwrap_or(1.0))
    } else { dz_hint.unwrap_or(1.0) };

    let meta = VolumeMeta {
        series_uid: series_uid.unwrap_or_default(),
        rows, cols, nslices,
        spacing: (pixel_spacing.0, pixel_spacing.1, dz),
    };
    Ok((slices, meta))
}

/// Construit un volume HU (i16) à partir des `slices` scannées.
pub fn build_volume(slices: &[SliceMeta]) -> Result<Vec<i16>, Box<dyn std::error::Error>> {
    let rows = slices[0].rows; let cols = slices[0].cols; let nslices = slices.len();
    let mut vol: Vec<i16> = vec![0; rows * cols * nslices];

    for (k, sm) in slices.iter().enumerate() {
        let (obj, _ts) = open_any_dicom(&sm.path)?;
        let bytes = obj.element(tags::PIXEL_DATA)?.to_bytes()?;
        let npix = rows * cols;
        for i in 0..npix {
            let lo = bytes[2*i];
            let hi = bytes[2*i + 1];
            let raw_i16 = if sm.pixrep_signed { i16::from_le_bytes([lo, hi]) } else {
                u16::from_le_bytes([lo, hi]) as i16
            };
            let hu = (raw_i16 as f32) * sm.slope + sm.intercept;
            vol[k*rows*cols + i] = hu.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        }
    }
    Ok(vol)
}

fn window_to_u8(v: f32, wc: f32, ww: f32) -> u8 {
    let ww = ww.max(1.0);
    let lo = wc - ww/2.0; let hi = wc + ww/2.0;
    (((v - lo) / (hi - lo) * 255.0).round()).clamp(0.0, 255.0) as u8
}

/// Produit une image 8-bit (grayscale) pour une vue donnée.
/// Retourne un buffer `Vec<u8>` et `(width,height)`.
pub fn mpr_slice(
    vol: &[i16], rows: usize, cols: usize, nslices: usize,
    view: View, index: usize, wc: f32, ww: f32
) -> (Vec<u8>, (usize, usize)) {
    match view {
        View::Axial => {
            let k = index.min(nslices - 1);
            let mut out = vec![0u8; rows*cols];
            for y in 0..rows {
                for x in 0..cols {
                    let idx = k*rows*cols + y*cols + x;
                    out[y*cols + x] = window_to_u8(vol[idx] as f32, wc, ww);
                }
            }
            (out, (cols, rows))
        }
        View::Sagittal => {
            let x0 = index.min(cols - 1);
            let mut out = vec![0u8; rows*nslices];
            for y in 0..rows {
                for k in 0..nslices {
                    let idx = k*rows*cols + y*cols + x0;
                    out[y*nslices + k] = window_to_u8(vol[idx] as f32, wc, ww);
                }
            }
            (out, (nslices, rows))
        }
        View::Coronal => {
            let y0 = index.min(rows - 1);
            let mut out = vec![0u8; nslices*cols];
            for k in 0..nslices {
                for x in 0..cols {
                    let idx = k*rows*cols + y0*cols + x;
                    out[k*cols + x] = window_to_u8(vol[idx] as f32, wc, ww);
                }
            }
            (out, (cols, nslices))
        }
    }
}
