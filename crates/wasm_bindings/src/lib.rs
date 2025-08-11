use std::io::{Cursor};
use wasm_bindgen::prelude::*;
use js_sys::{Array, Uint8Array};

use dicom_object::InMemDicomObject;
use dicom_dictionary_std::tags;
use dicom_transfer_syntax_registry::entries::{EXPLICIT_VR_LITTLE_ENDIAN, IMPLICIT_VR_LITTLE_ENDIAN};

fn parse_f32_list(s: &str) -> Vec<f32> {
    s.split('\\').filter_map(|x| x.trim().parse::<f32>().ok()).collect()
}

// lit un objet DICOM depuis des bytes (dataset brut, sans File Meta)
fn open_any_dicom_from_bytes(bytes: &[u8]) -> Result<InMemDicomObject, String> {
    // 1) Explicit VR Little Endian
    let mut cur = Cursor::new(bytes);
    if let Ok(obj) = InMemDicomObject::read_dataset_with_ts(&mut cur, &EXPLICIT_VR_LITTLE_ENDIAN.erased()) {
        return Ok(obj);
    }
    // 2) Implicit VR Little Endian
    let mut cur2 = Cursor::new(bytes);
    if let Ok(obj) = InMemDicomObject::read_dataset_with_ts(&mut cur2, &IMPLICIT_VR_LITTLE_ENDIAN.erased()) {
        return Ok(obj);
    }
    Err("Impossible d'ouvrir le dataset DICOM (bytes)".into())
}

#[wasm_bindgen]
pub struct MprImage {
    pub width: u32,
    pub height: u32,
    data: Uint8Array, // grayscale 8-bit
}

#[wasm_bindgen]
impl MprImage {
    #[wasm_bindgen(getter)]
    pub fn data(&self) -> Uint8Array {
        self.data.clone()
    }
}

fn window_to_u8(v: f32, wc: f32, ww: f32) -> u8 {
    let ww = ww.max(1.0);
    let lo = wc - ww/2.0;
    let hi = wc + ww/2.0;
    (((v - lo) / (hi - lo) * 255.0).round()).clamp(0.0, 255.0) as u8
}

/// Entrée: deux tableaux parallèles de même taille:
/// - `names`: Array de strings (noms des fichiers)
/// - `files`: Array de Uint8Array (bytes de chaque DICOM)
/// Sortie: image MPR **axiale** au milieu du volume (grayscale 8-bit) + dims.
/// Vue/min/max seront paramétrables ensuite.
#[wasm_bindgen]
pub fn mpr_axial_mid(_names: Array, files: Array, wc: f32, ww: f32) -> Result<MprImage, JsValue> {
    // 1) Lire tous les objets et collecter les coupes d'une même série
    let mut slices: Vec<(usize, f64, usize, usize, f32, f32, bool, Vec<u8>)> = Vec::new();
    // ^ (index fichier, z, rows, cols, slope, intercept, signed, pixel_bytes)

    // orientation par défaut (lignes/colonnes)
    let mut iop: [f32; 6] = [1.0,0.0,0.0, 0.0,1.0,0.0];

    let n = files.length() as usize;
    for i in 0..n {
        let u8arr = Uint8Array::from(files.get(i as u32));
        let mut bytes = vec![0u8; u8arr.length() as usize];
        u8arr.copy_to(&mut bytes[..]);

        let obj = open_any_dicom_from_bytes(&bytes).map_err(|e| JsValue::from_str(&e))?;

        let rows = obj.element(tags::ROWS).ok()
            .and_then(|e| e.to_int::<u16>().ok()).unwrap_or(0) as usize;
        let cols = obj.element(tags::COLUMNS).ok()
            .and_then(|e| e.to_int::<u16>().ok()).unwrap_or(0) as usize;
        if rows == 0 || cols == 0 { continue; } // pas une image 2D

        if let Ok(e) = obj.element(tags::IMAGE_ORIENTATION_PATIENT) {
            if let Ok(s) = e.to_str() {
                let v = parse_f32_list(&s);
                if v.len() == 6 { iop.copy_from_slice(&[v[0],v[1],v[2], v[3],v[4],v[5]]); }
            }
        }
        let ipp_v = obj.element(tags::IMAGE_POSITION_PATIENT).ok()
            .and_then(|e| e.to_str().ok()).map(|s| parse_f32_list(&s)).unwrap_or_default();

        // normale = r x c
        let r = [iop[0], iop[1], iop[2]];
        let c = [iop[3], iop[4], iop[5]];
        let nrm = [ r[1]*c[2]-r[2]*c[1], r[2]*c[0]-r[0]*c[2], r[0]*c[1]-r[1]*c[0] ];
        let z = if ipp_v.len() == 3 {
            (ipp_v[0]*nrm[0] + ipp_v[1]*nrm[1] + ipp_v[2]*nrm[2]) as f64
        } else { 0.0 };

        let slope: f32 = obj.element(tags::RESCALE_SLOPE).ok()
            .and_then(|e| e.to_str().ok()).and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let intercept: f32 = obj.element(tags::RESCALE_INTERCEPT).ok()
            .and_then(|e| e.to_str().ok()).and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let signed = obj.element(tags::PIXEL_REPRESENTATION).ok()
            .and_then(|e| e.to_int::<u16>().ok()).unwrap_or(0) == 1;

        // garde aussi les bytes PixelData (pour éviter de relire)
        let pix = obj.element(tags::PIXEL_DATA)
            .map_err(|_| JsValue::from_str("Pixel Data introuvable"))?
            .to_bytes()
            .map_err(|_| JsValue::from_str("Pixel Data introuvable"))?
            .into_owned();

        slices.push((i, z, rows, cols, slope, intercept, signed, pix));
    }

    if slices.is_empty() {
        return Err(JsValue::from_str("Aucune image lisible"));
    }

    // 2) Trier par z (ordre des coupes) et construire volume HU (i16)
    slices.sort_by(|a,b| a.1.partial_cmp(&b.1).unwrap());
    let rows = slices[0].2; let cols = slices[0].3; let ns = slices.len();
    let mut vol: Vec<i16> = vec![0; rows*cols*ns];

    for (k, (_idx, _z, rowsk, colsk, slope, intercept, signed, pix)) in slices.iter().enumerate() {
        debug_assert_eq!(*rowsk, rows); debug_assert_eq!(*colsk, cols);
        let npix = rows * cols;
        for i in 0..npix {
            let lo = pix[2*i];
            let hi = pix[2*i + 1];
            let raw_i16 = if *signed { i16::from_le_bytes([lo, hi]) } else { u16::from_le_bytes([lo, hi]) as i16 };
            let hu = (raw_i16 as f32) * *slope + *intercept;
            vol[k*rows*cols + i] = hu.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        }
    }

    // 3) MPR axiale au milieu
    let k = ns / 2;
    let mut out = vec![0u8; rows*cols];
    for y in 0..rows {
        for x in 0..cols {
            let idx = k*rows*cols + y*cols + x;
            out[y*cols + x] = window_to_u8(vol[idx] as f32, wc, ww);
        }
    }

    let arr = Uint8Array::new_with_length(out.len() as u32);
    arr.copy_from(&out);
    Ok(MprImage { width: cols as u32, height: rows as u32, data: arr })
}
