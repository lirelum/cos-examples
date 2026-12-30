/* Freestanding C11 restricted-stack passive BMP Image handler + fault trap. */
#include <cos/cos_rt.h>
#include <cos/gen/formats_image.h>

static uint16_t read_u16_le(const uint8_t *p) {
    return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
}

static uint32_t read_u32_le(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static int32_t read_i32_le(const uint8_t *p) {
    uint32_t n = read_u32_le(p);
    return n <= INT32_MAX ? (int32_t)n : -1 - (int32_t)~n;
}

static cos_ipc_error_t parse_bmp(const uint8_t *data, uint64_t len, cos_dimensions_t *out) {
    if (len < 26u || data[0] != 'B' || data[1] != 'M') {
        return COS_INVALID_ARG;
    }
    uint64_t file_size = (uint64_t)read_u32_le(data + 2);
    uint64_t pixel_offset = (uint64_t)read_u32_le(data + 10);
    uint64_t dib_size = (uint64_t)read_u32_le(data + 14);

    if (file_size != 0 && file_size > len) {
        return COS_INVALID_ARG;
    }
    uint64_t header_end = 14u + dib_size;
    if (header_end < 14u || header_end > pixel_offset || pixel_offset > len) {
        return COS_INVALID_ARG;
    }

    if (dib_size == 12u) {
        uint32_t w = (uint32_t)read_u16_le(data + 18);
        uint32_t h = (uint32_t)read_u16_le(data + 20);
        if (w == 0 || h == 0) return COS_INVALID_ARG;
        out->width = w;
        out->height = h;
        return COS_OK;
    }
    if (dib_size >= 40u) {
        int32_t w = read_i32_le(data + 18);
        int32_t h = read_i32_le(data + 22);
        if (w <= 0 || h == 0) return COS_INVALID_ARG;
        out->width = (uint32_t)w;
        out->height = h < 0 ? (uint32_t)(-(int64_t)h) : (uint32_t)h;
        return COS_OK;
    }
    return COS_INVALID_ARG;
}

static cos_ipc_error_t bmp_dimensions(
    cos_server_call_t *call, cos_cap_t data, cos_dimensions_t *out
) {
    (void)call;
    if (data == COS_CAP_NONE) {
        return COS_INVALID_ARG;
    }
    cos_map_result_t mapped = cos_buffer_map(data, false);
    if (mapped.error != COS_OK) {
        return mapped.error;
    }
    const uint8_t *bytes = (const uint8_t *)(uintptr_t)mapped.vaddr;
    /* Deterministic fault trigger for C passive fault-isolation tests. */
    if (mapped.size >= 4u &&
        bytes[0] == 'T' && bytes[1] == 'R' && bytes[2] == 'A' && bytes[3] == 'P') {
        cos_buffer_unmap(mapped.vaddr);
        cos_trap();
    }
    cos_ipc_error_t err = parse_bmp(bytes, mapped.size, out);
    cos_ipc_error_t unmap_err = cos_buffer_unmap(mapped.vaddr);
    return err != COS_OK ? err : unmap_err;
}

static cos_ipc_error_t bmp_format_id(
    cos_server_call_t *call, cos_cap_t data, cos_image_format_t *out
) {
    (void)call;
    (void)data;
    *out = COS_IMAGE_FORMAT_BMP;
    return COS_OK;
}

static const cos_image_ops_t image_ops = {
    .dimensions = bmp_dimensions,
    .format_id = bmp_format_id,
};

void cos_main(void) {
    const cos_facet_t facets[] = {
        {COS_IMAGE_SCHEMA, COS_OWNER_FACET_BADGE + 1u, 1u, true, &image_ops, cos_image_dispatch},
    };
    cos_object_serve(NULL, facets, 1u);
}
