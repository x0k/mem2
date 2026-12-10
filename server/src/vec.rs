//! Int8 vector quantisation and the `vec0` KNN query.
//!
//! Layout on disk: a plain blob of `dim` signed bytes, which is exactly what
//! sqlite-vec's `int8[dim]` column expects — no header, no packing of our own.

use anyhow::{Context as _, Result, bail};
use rusqlite::{Connection, params};

/// One search hit from the vector index.
#[derive(Debug, Clone)]
pub struct Match {
    pub chunk_id: i64,
    pub document_seq: i64,
    /// Cosine distance, `1 - cos(theta)`: 0 identical, 1 orthogonal.
    pub distance: f64,
}

/// Turns f32 embedding output into the int8 storage form.
///
/// The vector is normalised to unit L2 first, then each component is scaled by
/// 127 and rounded to nearest. Normalising is the load-bearing step: `bge-m3`
/// embeddings are not exactly unit length, and an un-normalised int8 encoding
/// would let a long, generic document out-score a precise match under L2.
/// Clamping to `[-127, 127]` keeps the stored bytes inside the signed range the
/// column declares (`-128` would be a valid int8 but asymmetric rounding around
/// it is a trap, so it is avoided).
pub fn quantize(v: &[f32]) -> Vec<i8> {
    let mut mag = 0.0f64;
    for &x in v {
        mag += f64::from(x) * f64::from(x);
    }
    let mag = mag.sqrt();

    if !mag.is_finite() || mag < 1e-9 {
        // A zero (or NaN) embedding carries no direction; store all zeros, which
        // cosine treats as maximally distant rather than as a match.
        return vec![0i8; v.len()];
    }

    let scale = 127.0 / mag;
    v.iter()
        .map(|&x| {
            let s = (f64::from(x) * scale).round();
            // `round` then clamp: never wrap, never saturate to -128.
            let s = s.clamp(-127.0, 127.0);
            s as i8
        })
        .collect()
}

/// Validates one embedding from the API before it is stored.
pub fn check_embedding(v: &[f32], expect_dim: usize) -> Result<()> {
    if v.len() != expect_dim {
        bail!(
            "embedding model returned {} dimensions, expected {expect_dim}",
            v.len()
        );
    }
    if !v.iter().all(|x| x.is_finite()) {
        bail!("embedding model returned a non-finite component");
    }
    Ok(())
}

/// Stores one chunk's vector, replacing any previous one.
///
/// Two things sqlite-vec 0.1.9 does not do, both found empirically:
/// * `UPSERT` is not implemented for `vec0` (`INSERT ... ON CONFLICT` and
///   `INSERT OR REPLACE` both fail with a `UNIQUE constraint failed` on the
///   primary key), so a replace is a `DELETE` followed by an `INSERT`.
/// * A bound blob is read as a float32 vector unless the value carries the
///   int8 subtype, so the byte slice has to go through `vec_int8(...)`. That
///   wrapper is what tags it; without it an int8 column rejects the insert.
pub fn upsert(
    conn: &Connection,
    user_id: i64,
    chunk_id: i64,
    document_seq: i64,
    vector: &[i8],
) -> Result<()> {
    conn.execute("DELETE FROM chunk_vec WHERE chunk_id = ?1", [chunk_id])
        .with_context(|| format!("vec0 delete of chunk {chunk_id}"))?;
    conn.execute(
        "INSERT INTO chunk_vec (chunk_id, document_seq, user_id, embedding)
         VALUES (?1, ?2, ?3, vec_int8(?4))",
        params![
            chunk_id,
            document_seq,
            user_id,
            crate::sqlite::i8_slice_to_blob(vector)
        ],
    )
    .with_context(|| format!("vec0 insert for chunk {chunk_id}"))?;
    Ok(())
}

pub fn delete(conn: &Connection, chunk_id: i64) -> Result<()> {
    conn.execute("DELETE FROM chunk_vec WHERE chunk_id = ?1", [chunk_id])?;
    Ok(())
}

/// KNN over one user's vectors.
///
/// `user_id` is a metadata column on `chunk_vec`, so it is applied inside the KNN
/// query as an equality prefilter: another user's chunks never enter the candidate
/// set, and `k` counts only this user's neighbours.
///
/// `k` is a bound on examined candidates, not on returned rows: with
/// `min_distance` set, a query whose nearest neighbours are all noise yields
/// fewer than `k` hits (possibly none), which is the correct answer for a search
/// box.
pub fn search(
    conn: &Connection,
    user_id: i64,
    query: &[i8],
    k: usize,
    min_distance: Option<f64>,
) -> Result<Vec<Match>> {
    let k = k.clamp(1, 4096);
    let sql = if min_distance.is_some() {
        "SELECT chunk_id, document_seq, distance FROM chunk_vec
         WHERE embedding MATCH vec_int8(?1) AND k = ?2 AND user_id = ?3 AND distance <= ?4
         ORDER BY distance"
    } else {
        "SELECT chunk_id, document_seq, distance FROM chunk_vec
         WHERE embedding MATCH vec_int8(?1) AND k = ?2 AND user_id = ?3
         ORDER BY distance"
    };

    let mut stmt = conn.prepare(sql).context("prepare vec0 KNN query")?;
    let rows = if let Some(max) = min_distance {
        stmt.query_map(
            params![
                crate::sqlite::i8_slice_to_blob(query),
                k as i64,
                user_id,
                max
            ],
            read_match,
        )
    } else {
        stmt.query_map(
            params![crate::sqlite::i8_slice_to_blob(query), k as i64, user_id],
            read_match,
        )
    }
    .context("run vec0 KNN query")?;

    rows.map(|r| r.context("read vec0 KNN row")).collect()
}

/// The stored vectors of one document's chunks, in ordinal order.
///
/// Read through the `chunk` join so the order is chunk order rather than
/// `chunk_vec` storage order; related-document sampling spreads its queries
/// evenly over the document, which only means anything in this order.
pub fn vectors_for_document(
    conn: &Connection,
    user_id: i64,
    document_seq: i64,
) -> Result<Vec<Vec<i8>>> {
    let mut stmt = conn
        .prepare(
            "SELECT v.embedding FROM chunk_vec v
             JOIN chunk c ON c.id = v.chunk_id
             WHERE v.document_seq = ?1 AND v.user_id = ?2
             ORDER BY c.ordinal, c.id",
        )
        .context("prepare document vector read")?;
    let rows = stmt
        .query_map(params![document_seq, user_id], |r| {
            r.get::<_, Vec<u8>>(0)
                .map(|bytes| bytes.iter().map(|b| *b as i8).collect::<Vec<i8>>())
        })
        .context("read document vectors")?;
    rows.collect::<Result<_, _>>()
        .context("collect document vectors")
}

fn read_match(r: &rusqlite::Row<'_>) -> rusqlite::Result<Match> {
    Ok(Match {
        chunk_id: r.get(0)?,
        document_seq: r.get(1)?,
        distance: r.get(2)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Expect;
    use crate::sqlite::{i8_slice_to_blob, open_in_memory};
    use crate::store::DEFAULT_USER_ID;

    fn db(dim: i64) -> Connection {
        open_in_memory(&Expect::new("test-model", dim)).unwrap()
    }

    #[test]
    fn quantized_vectors_round_trip_exactly() {
        // Values chosen so x * 127 lands on integers: the guarantee we rely on
        // when comparing quantised vectors for equality.
        let raw = [1.0f32, -0.5, 0.25, 0.0, -0.125, 0.5, 1.0, -1.0];
        let mag = raw.iter().map(|x| x * x).sum::<f32>().sqrt();
        let unit: Vec<f32> = raw.iter().map(|x| x / mag).collect();
        let q = quantize(&unit);
        assert_eq!(i8_slice_to_blob(&q).len(), 8, "one byte per dimension");
        // Round-trip through SQLite unchanged.
        let conn = db(8);
        upsert(&conn, DEFAULT_USER_ID, 1, 1, &q).unwrap();
        let stored: Vec<u8> = conn
            .query_row(
                "SELECT embedding FROM chunk_vec WHERE chunk_id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stored, i8_slice_to_blob(&q).to_vec());
        assert!(q.iter().all(|&b| b.unsigned_abs() <= 127));
    }

    #[test]
    fn normalisation_makes_length_independent_of_magnitude() {
        let a = quantize(&[3.0, 0.0, 0.0, 0.0]);
        let b = quantize(&[0.001, 0.0, 0.0, 0.0]);
        assert_eq!(a, b, "same direction, different magnitude -> same int8");
    }

    #[test]
    fn clamping_keeps_values_in_range() {
        // One dominant component: it saturates at 127, the rest stay small.
        let q = quantize(&[1000.0, 1.0, -1.0, 0.0]);
        assert!(q.iter().all(|&b| (-127..=127).contains(&b)));
        assert_eq!(q[0], 127);
    }

    #[test]
    fn zero_and_nan_vectors_do_not_poison_the_index() {
        let z = quantize(&[0.0, 0.0, 0.0, 0.0]);
        assert_eq!(z, vec![0i8; 4]);
        let n = quantize(&[f32::NAN, 1.0, 0.0, 0.0]);
        assert_eq!(n, vec![0i8; 4]);
    }

    #[test]
    fn quantization_error_is_small_enough_to_preserve_ranking() {
        // A query and three documents with deliberately different similarities.
        let query = [1.0f32, 0.0, 0.0, 0.0];
        let docs = [
            [1.0f32, 0.0, 0.0, 0.0], // identical
            [0.9, 0.44, 0.0, 0.0],   // close
            [0.0, 1.0, 0.0, 0.0],    // orthogonal
        ];
        let conn = db(4);
        for (i, d) in docs.iter().enumerate() {
            let unit: Vec<f32> = {
                let m = d.iter().map(|x| x * x).sum::<f32>().sqrt();
                d.iter().map(|x| x / m).collect()
            };
            upsert(
                &conn,
                DEFAULT_USER_ID,
                (i + 1) as i64,
                (i + 1) as i64,
                &quantize(&unit),
            )
            .unwrap();
        }
        let q_unit: Vec<f32> = query
            .iter()
            .map(|x| x / query.iter().map(|x| x * x).sum::<f32>().sqrt())
            .collect();
        let hits = search(&conn, DEFAULT_USER_ID, &quantize(&q_unit), 3, None).unwrap();
        let ids: Vec<i64> = hits.iter().map(|h| h.chunk_id).collect();
        assert_eq!(
            ids,
            vec![1, 2, 3],
            "quantisation must not reorder: {hits:?}"
        );
    }

    #[test]
    fn min_distance_filters_irrelevant_neighbours() {
        let conn = db(4);
        upsert(
            &conn,
            DEFAULT_USER_ID,
            1,
            1,
            &quantize(&[1.0, 0.0, 0.0, 0.0]),
        )
        .unwrap();
        upsert(
            &conn,
            DEFAULT_USER_ID,
            2,
            2,
            &quantize(&[0.0, 1.0, 0.0, 0.0]),
        )
        .unwrap();
        let q = quantize(&[1.0, 0.0, 0.0, 0.0]);

        let all = search(&conn, DEFAULT_USER_ID, &q, 2, None).unwrap();
        assert_eq!(all.len(), 2);
        assert!((all[1].distance - 1.0).abs() < 1e-6);

        let tight = search(&conn, DEFAULT_USER_ID, &q, 2, Some(0.2)).unwrap();
        assert_eq!(tight.len(), 1);
        assert_eq!(tight[0].chunk_id, 1);

        let none = search(&conn, DEFAULT_USER_ID, &q, 2, Some(-0.5)).unwrap();
        assert!(none.is_empty(), "everything is further than the threshold");
    }

    #[test]
    fn empty_index_returns_nothing() {
        let conn = db(4);
        let hits = search(
            &conn,
            DEFAULT_USER_ID,
            &quantize(&[1.0, 0.0, 0.0, 0.0]),
            10,
            None,
        )
        .unwrap();
        assert!(hits.is_empty());
    }

    #[test]
    fn check_embedding_rejects_wrong_width() {
        assert!(check_embedding(&[0.1; 8], 1024).is_err());
        assert!(check_embedding(&[0.1; 4], 4).is_ok());
        assert!(check_embedding(&[0.1, f32::NAN, 0.0, 0.0], 4).is_err());
    }
}
