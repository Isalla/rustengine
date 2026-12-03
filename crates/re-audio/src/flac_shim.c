/* Winziger Helfer für das `flac`-Feature: kapselt die libFLAC-
 * Stream-API hinter zwei flachen Funktionen, damit Rust keine
 * undurchsichtigen Struct-Layouts anfassen muss.
 *
 * - encode: interleaved f32 (±1.0 wie im Kern) -> verlustfreie
 *   Integer-Spur mit gewählter Bittiefe.
 * - decode: schiebt die Bytes durch den Push-Decoder und liest das
 *   Format (Kanäle, Rate, Tiefe) aus dem STREAMINFO-Kopf; die
 *   Samples selbst werden verworfen — Bitgleichheit gilt bei FLAC
 *   per Formatverheißung, nicht per Verdacht.
 *
 * Fehlercodes: 0 = gut; 1 = Anlage abgelehnt; 2 = Datenstrom oder
 * Verarbeitung abgelehnt. */
#include <FLAC/stream_decoder.h>
#include <FLAC/stream_encoder.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    unsigned char *out;
    size_t cap;
    size_t len;
} Sink;

static FLAC__StreamEncoderWriteStatus on_write(
    const FLAC__StreamEncoder *enc, const FLAC__byte buffer[],
    size_t bytes, unsigned samples, unsigned current_frame, void *client) {
    (void)enc; (void)samples; (void)current_frame;
    Sink *s = (Sink *)client;
    if (s->len + bytes > s->cap) return FLAC__STREAM_ENCODER_WRITE_STATUS_FATAL_ERROR;
    if (bytes) memcpy(s->out + s->len, buffer, bytes);
    s->len += bytes;
    return FLAC__STREAM_ENCODER_WRITE_STATUS_OK;
}

int re_flac_encode(const float *f32, unsigned samples, unsigned channels,
                   unsigned rate, unsigned bits,
                   unsigned char *out, size_t cap, size_t *written) {
    FLAC__StreamEncoder *enc = FLAC__stream_encoder_new();
    if (!enc) return 1;
    /* ±1.0-Ränder können bei 16 Bit haarscharf über den Ausschlag
     * laufen (32768) — Begrenzung ist Teil der Liefer-Ethik. */
    const double full = (double)(1u << (bits - 1)) - 1.0;
    FLAC__int32 *buf =
        (FLAC__int32 *)malloc((size_t)samples * channels * sizeof(FLAC__int32));
    if (!buf) { FLAC__stream_encoder_delete(enc); return 1; }
    size_t n = (size_t)samples * channels;
    for (size_t i = 0; i < n; i++) {
        double v = (double)f32[i] * full;
        if (v > full) v = full;
        if (v < -full) v = -full;
        buf[i] = (FLAC__int32)(v < 0 ? v - 0.5 : v + 0.5);
    }
    Sink sink = { out, cap, 0 };
    /* Format kommt über Setter — init_stream kennt nur die Callbacks. */
    int rc = 0;
    if (!FLAC__stream_encoder_set_channels(enc, channels) ||
        !FLAC__stream_encoder_set_bits_per_sample(enc, bits) ||
        !FLAC__stream_encoder_set_sample_rate(enc, rate) ||
        !FLAC__stream_encoder_set_total_samples_estimate(enc, samples)) {
        rc = 1;
    }
    FLAC__StreamEncoderInitStatus st = FLAC__STREAM_ENCODER_INIT_STATUS_OK;
    if (!rc) {
        st = FLAC__stream_encoder_init_stream(
            enc, on_write, /*seek*/ 0, /*tell*/ 0, /*metadata*/ 0, &sink);
        if (st != FLAC__STREAM_ENCODER_INIT_STATUS_OK) rc = 1;
    }
    if (!rc && !FLAC__stream_encoder_process_interleaved(enc, buf, samples)) {
        rc = 2;
    }
    if (!rc && !FLAC__stream_encoder_finish(enc)) rc = 2;
    *written = sink.len;
    free(buf);
    (void)FLAC__stream_encoder_delete(enc);
    return rc;
}

typedef struct {
    const unsigned char *b;
    size_t len;
    size_t pos;
    /* Kopf-Ergebnis: */
    int have; /* 0 = noch nicht, 1 = Kopf stehen, -1 = Fehler */
    unsigned channels;
    unsigned rate;
    unsigned bits;
} Head;

static FLAC__StreamDecoderReadStatus on_read(
    const FLAC__StreamDecoder *dec, FLAC__byte buffer[], size_t *bytes,
    void *client) {
    (void)dec;
    Head *h = (Head *)client;
    size_t want = *bytes;
    size_t left = h->len > h->pos ? h->len - h->pos : 0;
    size_t take = want < left ? want : left;
    if (take) memcpy(buffer, h->b + h->pos, take);
    h->pos += take;
    *bytes = take;
    return take ? FLAC__STREAM_DECODER_READ_STATUS_CONTINUE
                : FLAC__STREAM_DECODER_READ_STATUS_END_OF_STREAM;
}

static FLAC__StreamDecoderWriteStatus on_frame(
    const FLAC__StreamDecoder *dec, const FLAC__Frame *frame,
    const FLAC__int32 *const buffer[], void *client) {
    (void)dec; (void)frame; (void)buffer; (void)client;
    return FLAC__STREAM_DECODER_WRITE_STATUS_CONTINUE;
}

static FLAC__StreamDecoderLengthStatus on_length(
    const FLAC__StreamDecoder *dec, FLAC__uint64 *total_bytes, void *client) {
    (void)dec;
    *total_bytes = ((Head *)client)->len;
    return FLAC__STREAM_DECODER_LENGTH_STATUS_OK;
}

static FLAC__bool on_eof(const FLAC__StreamDecoder *dec, void *client) {
    (void)dec;
    Head *h = (Head *)client;
    return h->pos >= h->len;
}

static void on_dm(const FLAC__StreamDecoder *dec,
                  const FLAC__StreamMetadata *md, void *client) {
    (void)dec;
    if (md->type == FLAC__METADATA_TYPE_STREAMINFO) {
        Head *h = (Head *)client;
        h->have = 1;
        h->channels = md->data.stream_info.channels;
        h->rate = md->data.stream_info.sample_rate;
        h->bits = md->data.stream_info.bits_per_sample;
    }
}

static void on_de(const FLAC__StreamDecoder *dec,
                  FLAC__StreamDecoderErrorStatus st, void *client) {
    (void)dec; (void)st;
    ((Head *)client)->have = -1;
}

int re_flac_decode(const unsigned char *in, size_t len,
                   unsigned *channels, unsigned *rate, unsigned *bits) {
    FLAC__StreamDecoder *dec = FLAC__stream_decoder_new();
    if (!dec) return 1;
    Head h;
    memset(&h, 0, sizeof h);
    h.b = in;
    h.len = len;
    if (FLAC__stream_decoder_init_stream(
            dec, on_read, /*seek*/ 0, /*tell*/ 0, on_length, on_eof,
            on_frame, on_dm, on_de, &h) !=
        FLAC__STREAM_DECODER_INIT_STATUS_OK) {
        FLAC__stream_decoder_delete(dec);
        return 1;
    }
    /* Ganzen Strom durchlaufen: der Kopf steht zwar schon nach dem
     * ersten Metadata-Block, aber das Durchlaufen prüft mit, dass
     * die Frames wohlgeformt sind. */
    int rc = 0;
    if (!FLAC__stream_decoder_process_until_end_of_stream(dec)) rc = 2;
    FLAC__stream_decoder_finish(dec);
    FLAC__stream_decoder_delete(dec);
    if (h.have != 1) return 2;
    *channels = h.channels;
    *rate = h.rate;
    *bits = h.bits;
    return rc;
}
