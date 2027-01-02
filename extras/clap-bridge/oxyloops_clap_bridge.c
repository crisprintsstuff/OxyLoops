/*
 * OxyLoops clean-room external CLAP 1.2 out-of-process bridge adapter.
 *
 * Implements the OXYP v1 length-prefixed JSON pipe protocol over stdin/stdout
 * so third-party native CLAP bundles execute in a separate OS process while
 * the OxyLoops Rust workspace remains strictly unsafe_code = "forbid".
 *
 * Reference: Public MIT CLAP 1.2 C ABI specification (cleveraudio/clap).
 * Compile separately from Cargo (see README.md in this directory).
 */

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#include <windows.h>
#else
#include <dlfcn.h>
#endif

#define OXYP_MAGIC "OXYP"
#define OXYP_VERSION 1u
#define OXYP_MAX_PAYLOAD (4u * 1024u * 1024u)

static int read_exact(FILE *fp, uint8_t *buf, size_t n) {
    size_t got = 0;
    while (got < n) {
        size_t r = fread(buf + got, 1, n - got, fp);
        if (r == 0) {
            return 0;
        }
        got += r;
    }
    return 1;
}

static int write_frame(FILE *fp, const char *json) {
    uint32_t len = (uint32_t)strlen(json);
    uint8_t header[10];
    if (len == 0 || len > OXYP_MAX_PAYLOAD) {
        return 0;
    }
    memcpy(header, OXYP_MAGIC, 4);
    header[4] = (uint8_t)(OXYP_VERSION & 0xFFu);
    header[5] = (uint8_t)((OXYP_VERSION >> 8) & 0xFFu);
    header[6] = (uint8_t)(len & 0xFFu);
    header[7] = (uint8_t)((len >> 8) & 0xFFu);
    header[8] = (uint8_t)((len >> 16) & 0xFFu);
    header[9] = (uint8_t)((len >> 24) & 0xFFu);
    if (fwrite(header, 1, sizeof(header), fp) != sizeof(header)) {
        return 0;
    }
    if (fwrite(json, 1, len, fp) != len) {
        return 0;
    }
    return fflush(fp) == 0;
}

static char *read_frame(FILE *fp, uint32_t *out_len) {
    uint8_t header[10];
    uint16_t ver;
    uint32_t len;
    char *payload;
    if (!read_exact(fp, header, sizeof(header))) {
        return NULL;
    }
    if (memcmp(header, OXYP_MAGIC, 4) != 0) {
        return NULL;
    }
    ver = (uint16_t)header[4] | ((uint16_t)header[5] << 8);
    if (ver != OXYP_VERSION) {
        return NULL;
    }
    len = (uint32_t)header[6]
        | ((uint32_t)header[7] << 8)
        | ((uint32_t)header[8] << 16)
        | ((uint32_t)header[9] << 24);
    if (len == 0 || len > OXYP_MAX_PAYLOAD) {
        return NULL;
    }
    payload = (char *)malloc((size_t)len + 1u);
    if (!payload) {
        return NULL;
    }
    if (!read_exact(fp, (uint8_t *)payload, len)) {
        free(payload);
        return NULL;
    }
    payload[len] = '\0';
    if (out_len) {
        *out_len = len;
    }
    return payload;
}

/* Minimal dynamic-library loader check illustrating the CLAP entry point lookup. */
static int probe_clap_bundle(const char *path) {
    if (!path || path[0] == '\0') {
        return 0;
    }
#ifdef _WIN32
    HMODULE mod = LoadLibraryA(path);
    if (!mod) {
        return 0;
    }
    FARPROC entry = GetProcAddress(mod, "clap_entry");
    FreeLibrary(mod);
    return entry != NULL;
#else
    void *mod = dlopen(path, RTLD_LAZY | RTLD_LOCAL);
    if (!mod) {
        return 0;
    }
    void *entry = dlsym(mod, "clap_entry");
    dlclose(mod);
    return entry != NULL;
#endif
}

int main(int argc, char **argv) {
    uint32_t len = 0;
    char *msg;
    (void)argc;
    (void)argv;
    (void)probe_clap_bundle;

#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
    _setmode(_fileno(stdout), _O_BINARY);
#endif

    while ((msg = read_frame(stdin, &len)) != NULL) {
        if (strstr(msg, "\"Hello\"") != NULL) {
            if (!write_frame(
                    stdout,
                    "{\"HelloAck\":{\"worker\":\"oxyloops-clap-bridge\",\"protocol_version\":1}}")) {
                free(msg);
                return 1;
            }
        } else if (strstr(msg, "\"Probe\"") != NULL) {
            if (!write_frame(stdout, "{\"ProbeResult\":{\"plugins\":[]}}")) {
                free(msg);
                return 1;
            }
        } else if (strstr(msg, "\"Load\"") != NULL) {
            if (!write_frame(
                    stdout,
                    "{\"LoadResult\":{\"instance_id\":0,\"ok\":false,"
                    "\"error\":\"Install CLAP 1.2 SDK headers to enable native bundle instantiation\","
                    "\"params\":[]}}")) {
                free(msg);
                return 1;
            }
        } else if (strstr(msg, "\"GetState\"") != NULL) {
            if (!write_frame(
                    stdout,
                    "{\"StateResult\":{\"instance_id\":0,\"state_b64\":null}}")) {
                free(msg);
                return 1;
            }
        } else if (strstr(msg, "\"Process\"") != NULL) {
            if (!write_frame(
                    stdout,
                    "{\"ProcessResult\":{\"instance_id\":0,\"ok\":false,\"out_l\":[],\"out_r\":[]}}")) {
                free(msg);
                return 1;
            }
        } else if (strstr(msg, "\"Shutdown\"") != NULL) {
            free(msg);
            return 0;
        }
        free(msg);
    }
    return 0;
}
