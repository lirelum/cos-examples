/* Freestanding C11 Process filter supporting COSL args/env, redirected
 * stdin/stdout/stderr, and cross-language COSR record load/replace. */
#include <cos/cos_rt.h>
#include <cos/gen/core_foundation.h>
#include <cos/gen/core_persist.h>

enum {
    MODE_STREAM = 0,
    MODE_COSR_TRANSFORM = 1,
    MODE_COSR_READ = 2,
};

#define SLOT_RECORD_LOAD (COS_PROCESS_SLOT_APP_BASE + 0u)
#define SLOT_RECORD_REPLACE (COS_PROCESS_SLOT_APP_BASE + 1u)
#define SLOT_MEM_FACET (COS_PROCESS_SLOT_APP_BASE + 2u)

static bool slice_eq_cstr(cos_slice_t s, const char *lit) {
    uint32_t i = 0;
    while (lit[i] != '\0') {
        if (i >= s.len || s.ptr[i] != (uint8_t)lit[i]) return false;
        ++i;
    }
    return i == s.len;
}

static uint8_t transform_byte(uint8_t b, bool to_lower) {
    if (to_lower) {
        if (b >= 'A' && b <= 'Z') return (uint8_t)(b - 'A' + 'a');
    } else {
        if (b >= 'a' && b <= 'z') return (uint8_t)(b - 'a' + 'A');
    }
    return b;
}

static int32_t write_err(const cos_process_ctx_t *ctx, const char *msg) {
    uint32_t len = 0;
    while (msg[len] != '\0') ++len;
    (void)cos_process_write_stderr(ctx, (const uint8_t *)msg, len);
    return 1;
}

static int32_t run_stream_filter(const cos_process_ctx_t *ctx, bool to_lower, cos_slice_t prefix) {
    if (prefix.len > 0) {
        if (cos_process_write_stdout(ctx, prefix.ptr, prefix.len) != COS_OK) {
            return write_err(ctx, "c-filter: stdout write failed\n");
        }
    }
    uint8_t buf[256];
    for (;;) {
        uint32_t n = 0;
        if (cos_process_read_stdin(ctx, buf, sizeof buf, &n) != COS_OK) {
            return write_err(ctx, "c-filter: stdin read failed\n");
        }
        if (n == 0) {
            return 0;
        }
        for (uint32_t i = 0; i < n; ++i) {
            buf[i] = transform_byte(buf[i], to_lower);
        }
        if (cos_process_write_stdout(ctx, buf, n) != COS_OK) {
            return write_err(ctx, "c-filter: stdout write failed\n");
        }
    }
}

static int32_t run_cosr_transform(const cos_process_ctx_t *ctx, bool to_lower, cos_slice_t prefix) {
    cos_cap_t load_cap = cos_process_extra_cap(ctx, SLOT_RECORD_LOAD, COS_RECORD_LOAD_SCHEMA);
    cos_cap_t repl_cap = cos_process_extra_cap(ctx, SLOT_RECORD_REPLACE, COS_RECORD_REPLACE_SCHEMA);
    cos_cap_t mem_cap = cos_process_extra_cap(ctx, SLOT_MEM_FACET, COS_MEMORY_FACET_SCHEMA);
    if (!load_cap || !repl_cap || !mem_cap) {
        return write_err(ctx, "c-filter: missing COSR capabilities\n");
    }

    cos_cap_t in_buf = COS_CAP_NONE;
    if (cos_record_load_load(load_cap, mem_cap, &in_buf) != COS_OK) {
        return write_err(ctx, "c-filter: record load failed\n");
    }
    cos_map_result_t mapped = cos_buffer_map(in_buf, false);
    if (mapped.error != COS_OK || mapped.size > 4096u) {
        if (mapped.error == COS_OK) cos_buffer_unmap(mapped.vaddr);
        cos_cap_drop(in_buf);
        return write_err(ctx, "c-filter: map loaded buffer failed\n");
    }

    cos_cosr_t env;
    if (cos_cosr_decode((const uint8_t *)(uintptr_t)mapped.vaddr, (uint32_t)mapped.size, &env) != COS_OK ||
        env.kind != COS_COSR_KIND_DOCUMENT) {
        cos_buffer_unmap(mapped.vaddr);
        cos_cap_drop(in_buf);
        return write_err(ctx, "c-filter: invalid input COSR\n");
    }

    uint8_t transformed[2048];
    if (prefix.len + env.payload_len > sizeof transformed) {
        cos_buffer_unmap(mapped.vaddr);
        cos_cap_drop(in_buf);
        return write_err(ctx, "c-filter: COSR payload too large\n");
    }
    uint32_t out_payload_len = 0;
    for (uint32_t i = 0; i < prefix.len; ++i) {
        transformed[out_payload_len++] = prefix.ptr[i];
    }
    for (uint32_t i = 0; i < env.payload_len; ++i) {
        transformed[out_payload_len++] = transform_byte(env.payload[i], to_lower);
    }

    cos_buffer_unmap(mapped.vaddr);
    cos_cap_drop(in_buf);

    static const uint8_t meta[] = "text/plain;lang=c";
    cos_cosr_t out_env = {
        .kind = COS_COSR_KIND_DOCUMENT,
        .meta = meta,
        .meta_len = sizeof meta - 1u,
        .payload = transformed,
        .payload_len = out_payload_len,
    };
    uint8_t encoded[2200];
    uint32_t enc_len = 0;
    if (cos_cosr_encode(&out_env, encoded, sizeof encoded, &enc_len) != COS_OK) {
        return write_err(ctx, "c-filter: encode COSR failed\n");
    }

    cos_cap_t out_buf = COS_CAP_NONE;
    if (cos_memory_facet_alloc_buffer(mem_cap, enc_len, &out_buf) != COS_OK) {
        return write_err(ctx, "c-filter: alloc output buffer failed\n");
    }
    cos_map_result_t out_map = cos_buffer_map(out_buf, true);
    if (out_map.error != COS_OK || out_map.size < enc_len) {
        if (out_map.error == COS_OK) cos_buffer_unmap(out_map.vaddr);
        cos_cap_drop(out_buf);
        return write_err(ctx, "c-filter: map output buffer failed\n");
    }
    uint8_t *dst = (uint8_t *)(uintptr_t)out_map.vaddr;
    for (uint32_t i = 0; i < enc_len; ++i) {
        dst[i] = encoded[i];
    }
    cos_buffer_unmap(out_map.vaddr);
    if (cos_buffer_seal(out_buf) != COS_OK) {
        cos_cap_drop(out_buf);
        return write_err(ctx, "c-filter: seal output buffer failed\n");
    }

    uint64_t rev = 0;
    cos_ipc_error_t repl_err = cos_record_replace_replace(repl_cap, out_buf, &rev);
    cos_cap_drop(out_buf);
    if (repl_err != COS_OK) {
        return write_err(ctx, "c-filter: record replace failed\n");
    }

    static const uint8_t ok_msg[] = "cosr-saved\n";
    (void)cos_process_write_stdout(ctx, ok_msg, sizeof ok_msg - 1u);
    return 0;
}

static int32_t run_cosr_read(const cos_process_ctx_t *ctx) {
    cos_cap_t load_cap = cos_process_extra_cap(ctx, SLOT_RECORD_LOAD, COS_RECORD_LOAD_SCHEMA);
    cos_cap_t mem_cap = cos_process_extra_cap(ctx, SLOT_MEM_FACET, COS_MEMORY_FACET_SCHEMA);
    if (!load_cap || !mem_cap) {
        return write_err(ctx, "c-filter: missing COSR read capabilities\n");
    }

    cos_cap_t in_buf = COS_CAP_NONE;
    if (cos_record_load_load(load_cap, mem_cap, &in_buf) != COS_OK) {
        return write_err(ctx, "c-filter: record load failed\n");
    }
    cos_map_result_t mapped = cos_buffer_map(in_buf, false);
    if (mapped.error != COS_OK || mapped.size > 4096u) {
        if (mapped.error == COS_OK) cos_buffer_unmap(mapped.vaddr);
        cos_cap_drop(in_buf);
        return write_err(ctx, "c-filter: map loaded buffer failed\n");
    }

    cos_cosr_t env;
    if (cos_cosr_decode((const uint8_t *)(uintptr_t)mapped.vaddr, (uint32_t)mapped.size, &env) != COS_OK ||
        env.kind != COS_COSR_KIND_DOCUMENT) {
        cos_buffer_unmap(mapped.vaddr);
        cos_cap_drop(in_buf);
        return write_err(ctx, "c-filter: invalid COSR envelope\n");
    }

    uint8_t sep = '\n';
    cos_ipc_error_t e1 = cos_process_write_stdout(ctx, env.meta, env.meta_len);
    cos_ipc_error_t e2 = (e1 == COS_OK) ? cos_process_write_stdout(ctx, &sep, 1u) : e1;
    cos_ipc_error_t e3 = (e2 == COS_OK) ? cos_process_write_stdout(ctx, env.payload, env.payload_len) : e2;

    cos_buffer_unmap(mapped.vaddr);
    cos_cap_drop(in_buf);
    if (e3 != COS_OK) {
        return write_err(ctx, "c-filter: stdout write failed\n");
    }
    return 0;
}

static int32_t filter_main(cos_process_ctx_t *ctx) {
    bool to_lower = false;
    int mode = MODE_STREAM;
    for (uint32_t i = 0; i < ctx->launch.argc; ++i) {
        cos_slice_t arg;
        if (!cos_launch_arg(&ctx->launch, i, &arg)) {
            return write_err(ctx, "c-filter: bad launch args\n");
        }
        if (slice_eq_cstr(arg, "--lower")) {
            to_lower = true;
        } else if (slice_eq_cstr(arg, "--upper")) {
            to_lower = false;
        } else if (slice_eq_cstr(arg, "--cosr-transform")) {
            mode = MODE_COSR_TRANSFORM;
        } else if (slice_eq_cstr(arg, "--cosr-read")) {
            mode = MODE_COSR_READ;
        } else {
            static const uint8_t msg[] = "c-filter: unknown argument\n";
            (void)cos_process_write_stderr(ctx, msg, sizeof msg - 1u);
            return 2;
        }
    }

    cos_slice_t prefix = {NULL, 0};
    (void)cos_launch_find_var(&ctx->launch, (const uint8_t *)"PREFIX", 6u, &prefix);

    switch (mode) {
    case MODE_COSR_TRANSFORM:
        return run_cosr_transform(ctx, to_lower, prefix);
    case MODE_COSR_READ:
        return run_cosr_read(ctx);
    default:
        return run_stream_filter(ctx, to_lower, prefix);
    }
}

void cos_main(void) {
    cos_process_serve(filter_main);
}
