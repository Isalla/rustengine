/* Bau-Prüfling: übersetzt sich nur, wenn libFLAC-Header da sind. */
#include <FLAC/stream_encoder.h>

int re_flac_probe(void) {
    return (int)sizeof(FLAC__StreamEncoderInitStatus);
}
