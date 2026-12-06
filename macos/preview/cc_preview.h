// SPDX-License-Identifier: Apache-2.0
// C interface of desktop-shell/cc-preview (libcc_preview.a). ORS.33.
#ifndef CC_PREVIEW_H
#define CC_PREVIEW_H
#include <stddef.h>
#include <stdint.h>
// The picture saved in a DWG or DXF file (the whole file in `data`), as a PNG no larger than `max` on its long side.
// Returns a buffer and sets *out_len; NULL when the file carries no picture. Free with cc_preview_free(p, len).
uint8_t *cc_preview_png(const uint8_t *data, size_t len, size_t max, size_t *out_len);
void cc_preview_free(uint8_t *p, size_t len);
#endif
