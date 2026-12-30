/* Freestanding C11 implementation of Redactor (sponsored Buffer + seal). */
#include <cos/cos_rt.h>
#include <cos/gen/apps_redactor.h>

static cos_ipc_error_t redact_mask(
    cos_server_call_t *call, const uint8_t *text, uint32_t len, cos_cap_t funding, cos_cap_t *out
) {
    (void)call;
    if (funding == COS_CAP_NONE || len == 0) {
        return COS_INVALID_ARG;
    }

    cos_cap_t writer = COS_CAP_NONE;
    COS_TRY(cos_memory_facet_alloc_buffer(funding, (uint64_t)len, &writer));

    cos_map_result_t mapped = cos_buffer_map(writer, true);
    if (mapped.error != COS_OK) {
        cos_cap_drop(writer);
        return mapped.error;
    }
    if (mapped.size != (uint64_t)len) {
        cos_buffer_unmap(mapped.vaddr);
        cos_cap_drop(writer);
        return COS_INVALID_ARG;
    }

    volatile uint8_t *dst = (volatile uint8_t *)(uintptr_t)mapped.vaddr;
    for (uint32_t i = 0; i < len; ++i) {
        uint8_t b = text[i];
        dst[i] = (b >= '0' && b <= '9') ? (uint8_t)'*' : b;
    }

    cos_ipc_error_t err = cos_buffer_unmap(mapped.vaddr);
    if (err == COS_OK) {
        err = cos_buffer_seal(writer);
    }
    cos_cap_t ro = COS_CAP_NONE;
    if (err == COS_OK) {
        err = cos_buffer_ro_facet(writer, &ro);
    }
    cos_cap_drop(writer);
    if (err != COS_OK) {
        if (ro != COS_CAP_NONE) cos_cap_drop(ro);
        return err;
    }
    *out = ro;
    return COS_OK;
}

static const cos_redact_ops_t redact_ops = {
    .mask = redact_mask,
};

void cos_main(void) {
    cos_redactor_serve(NULL, &redact_ops);
}
