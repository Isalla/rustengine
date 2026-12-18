//! Die definierte Aufteilung: Brocken als Teil des Arbeitsauftrags.
//!
//! Damit ein verteiltes Werk auf jeder Maschine bytegleich herauskommt,
//! darf die Einteilung nicht der Kernzahl entspringen (die ist von der
//! Maschine) — sie muss im Auftrag stehen. Diese beiden reinen Helfer
//! schneiden eine Liste in Brocken, und zwar immer auf dieselbe Art:
//!
//! * [`split_len`] schneidet nach fester Brockengröße — die Maschine
//!   mag 1 oder 64 Kerne haben, die Schnitte sitzen gleich.
//! * [`split_parts`] schneidet in eine vorgegebene Zahl Brocken — für
//!   Aufrufer, die die Zahl selbst setzen (und nicht aus der Kernezahl
//!   ablesen).

/// Schneidet `werke` in Brocken von höchstens `chunk_len` Stücken; der
/// letzte Brocken darf kürzer sein. Leere Eingabe liefert leere Liste.
///
/// Die Folge ist deterministisch: dieselbe Eingabe und dieselbe
/// Brockengröße ergeben auf jeder Maschine dieselben Brocken in
/// derselben Reihenfolge.
pub fn split_len<T>(werke: Vec<T>, chunk_len: usize) -> Vec<Vec<T>> {
    let chunk_len = chunk_len.max(1);
    let mut reste = werke;
    let mut out = Vec::new();
    while !reste.is_empty() {
        let n = chunk_len.min(reste.len());
        out.push(reste.drain(..n).collect());
    }
    out
}

/// Schneidet `werke` in höchstens `parts` nicht-leere Brocken, deren
/// Größen sich um höchstens eins unterscheiden; die größeren stehen
/// vorn. Leere Eingabe liefert leere Liste.
///
/// Achtung für die Paritäts-Doktrin: die Zahl der Brocken gehört in den
/// Arbeitsauftrag. Wer hier `Pool::threads()` durchreicht, macht die
/// Einteilung — und damit jede Fließkomma-Gruppierung — von der
/// Maschine abhängig.
pub fn split_parts<T>(werke: Vec<T>, parts: usize) -> Vec<Vec<T>> {
    let len = werke.len();
    if len == 0 {
        return Vec::new();
    }
    let parts = parts.clamp(1, len);
    let basis = len / parts;
    let ueberhang = len % parts;
    let mut reste = werke;
    let mut out = Vec::with_capacity(parts);
    for i in 0..parts {
        let n = basis + usize::from(i < ueberhang);
        out.push(reste.drain(..n).collect());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_len_deckt_lückenlos_ab() {
        let werke: Vec<u32> = (0..23).collect();
        let brocken = split_len(werke.clone(), 5);
        assert_eq!(
            brocken.iter().map(|b| b.len()).collect::<Vec<_>>(),
            vec![5, 5, 5, 5, 3]
        );
        assert_eq!(brocken.concat(), werke);
    }

    #[test]
    fn split_len_klemmt_null_ein_und_lässt_einzelstück_ganz() {
        assert_eq!(
            split_len(vec![1u8, 2, 3], 0),
            vec![vec![1], vec![2], vec![3]]
        );
        assert_eq!(split_len(vec![1u8], 7), vec![vec![1]]);
        assert!(split_len(Vec::<u8>::new(), 4).is_empty());
    }

    #[test]
    fn split_parts_gibt_größere_vorn_und_nie_leere() {
        let werke: Vec<u32> = (0..10).collect();
        let brocken = split_parts(werke.clone(), 3);
        assert_eq!(
            brocken.iter().map(|b| b.len()).collect::<Vec<_>>(),
            vec![4, 3, 3]
        );
        assert_eq!(brocken.concat(), werke);
    }

    #[test]
    fn split_parts_klemmt_parts_decken_und_leere() {
        let werke: Vec<u32> = (0..3).collect();
        assert_eq!(split_parts(werke.clone(), 9).len(), 3);
        assert_eq!(split_parts(werke, 0).len(), 1);
        assert!(split_parts(Vec::<u8>::new(), 4).is_empty());
    }
}
