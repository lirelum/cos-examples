/* Freestanding C11 implementation of Draft (Edit + Review + FpProbe).
 *
 * Keeps live IEEE-754 doubles in AAPCS64 callee-saved d8/d9 across
 * cos_cap_recv / cos_cap_reply_recv so native checkpoint and double restore
 * prove shim-sel4's FP/NEON safe-point spilling end-to-end. */
#include <cos/cos_rt.h>
#include <cos/gen/apps_draft.h>

#define FP_INIT_D8 UINT64_C(0x400921fb54442d18) /* pi */
#define FP_INIT_D9 UINT64_C(0x4005bf0a8b145769) /* e  */

typedef struct {
    uint8_t bytes[COS_DRAFT_CAPACITY];
    uint32_t len;
    uint64_t observed_d8;
    uint64_t observed_d9;
    uint32_t pending_fp_delta;
} draft_state_t;

static cos_ipc_error_t edit_append(
    cos_server_call_t *call, const uint8_t *data, uint32_t len
) {
    draft_state_t *st = (draft_state_t *)call->state;
    if (len > COS_DRAFT_CAPACITY - st->len) {
        return COS_BUFFER_TOO_SMALL;
    }
    for (uint32_t i = 0; i < len; ++i) {
        st->bytes[st->len + i] = data[i];
    }
    st->len += len;
    st->pending_fp_delta = len;
    return COS_OK;
}

static cos_ipc_error_t review_byte_at(
    cos_server_call_t *call, uint32_t offset, uint32_t *out
) {
    const draft_state_t *st = (const draft_state_t *)call->state;
    if (offset >= st->len) {
        return COS_NOT_FOUND;
    }
    *out = (uint32_t)st->bytes[offset];
    return COS_OK;
}

static cos_ipc_error_t fp_probe_bits(cos_server_call_t *call, uint64_t *out) {
    const draft_state_t *st = (const draft_state_t *)call->state;
    *out = st->observed_d8 ^ st->observed_d9;
    return COS_OK;
}

static const cos_edit_ops_t edit_ops = {.append = edit_append};
static const cos_review_ops_t review_ops = {.byte_at = review_byte_at};
static const cos_fp_probe_ops_t fp_ops = {.fp_bits = fp_probe_bits};

static inline void fp_init_regs(uint64_t d8_bits, uint64_t d9_bits) {
    __asm__ volatile(
        "fmov d8, %0\n\t"
        "fmov d9, %1\n\t"
        :
        : "r"(d8_bits), "r"(d9_bits)
        : "d8", "d9"
    );
}

static inline void fp_read_regs(uint64_t *d8_bits, uint64_t *d9_bits) {
    uint64_t a, b;
    __asm__ volatile(
        "fmov %0, d8\n\t"
        "fmov %1, d9\n\t"
        : "=r"(a), "=r"(b)
    );
    *d8_bits = a;
    *d9_bits = b;
}

/* Adds (double)delta * 0.125 directly to hardware register d8 using FADD. */
static inline void fp_add_delta_d8(uint32_t delta) {
    uint64_t eighth_bits = UINT64_C(0x3fc0000000000000); /* 0.125 exact */
    __asm__ volatile(
        "ucvtf d0, %w0\n\t"
        "fmov d1, %1\n\t"
        "fmul d0, d0, d1\n\t"
        "fadd d8, d8, d0\n\t"
        :
        : "r"(delta), "r"(eighth_bits)
        : "d0", "d1", "d8"
    );
}

void cos_main(void) {
    draft_state_t state = {0};
    const cos_facet_t facets[] = {
        {COS_EDIT_SCHEMA, UINT64_C(2), 1u, false, &edit_ops, cos_edit_dispatch},
        {COS_REVIEW_SCHEMA, UINT64_C(3), 1u, false, &review_ops, cos_review_dispatch},
        {COS_FP_PROBE_SCHEMA, UINT64_C(4), 1u, false, &fp_ops, cos_fp_probe_dispatch},
    };

    cos_cap_t ep = cos_self_info()->self_endpoint;
    uint8_t req_buf[COS_MAX_INLINE_PAYLOAD];
    uint8_t reply_buf[COS_MAX_INLINE_PAYLOAD];

    fp_init_regs(FP_INIT_D8, FP_INIT_D9);
    cos_recv_result_t req = cos_cap_recv(ep, req_buf, sizeof req_buf);

    for (;;) {
        fp_read_regs(&state.observed_d8, &state.observed_d9);
        state.pending_fp_delta = 0;

        uint32_t reply_len = 0;
        cos_cap_t reply_cap = COS_CAP_NONE;
        cos_ipc_error_t err = cos_object_handle_req(
            &state, facets, 3u, &req, req_buf, reply_buf, &reply_len, &reply_cap
        );
        if (err == COS_OK && state.pending_fp_delta != 0) {
            fp_add_delta_d8(state.pending_fp_delta);
        }

        req = cos_cap_reply_recv(ep, err, reply_buf, reply_len, reply_cap, req_buf, sizeof req_buf);
        if (reply_cap != COS_CAP_NONE) {
            cos_cap_drop(reply_cap);
        }
    }
}
