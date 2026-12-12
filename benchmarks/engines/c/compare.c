#define _POSIX_C_SOURCE 200809L
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef USE_MD4C
#include <md4c-html.h>
#else
#include <cmark.h>
#endif

typedef struct {
    char *data;
    size_t len;
    size_t capacity;
} Buffer;

static uint64_t now(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t))
        abort();
    return (uint64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

#ifdef USE_MD4C
static void append(const char *text, MD_SIZE n, void *ctx) {
    Buffer *b = ctx;
    if (!n)
        return;
    if (b->len + n > b->capacity) {
        b->capacity = (b->len + n) * 2;
        b->data = realloc(b->data, b->capacity);
        if (!b->data)
            abort();
    }
    memcpy(b->data + b->len, text, n);
    b->len += n;
}

static Buffer render(Buffer input) {
    size_t cap = input.len > 64 ? input.len : 64;
    Buffer out = {malloc(cap), 0, cap};
    if (!out.data)
        abort();
    if (md_html(input.data, input.len, append, &out, MD_DIALECT_COMMONMARK, 0))
        abort();
    return out;
}
#else
static Buffer render(Buffer input) {
    char *html = cmark_markdown_to_html(input.data, input.len, CMARK_OPT_UNSAFE);
    if (!html)
        abort();
    return (Buffer){html, strlen(html), 0};
}
#endif

static void pass(Buffer *inputs, int count) {
    for (int i = 0; i < count; i++)
        free(render(inputs[i]).data);
}

int main(int argc, char **argv) {
    if (argc < 5)
        return 1;
    uint64_t warmup = strtoull(argv[2], NULL, 10) * 1000000;
    int samples = atoi(argv[3]), count = argc - 4;
    Buffer *inputs = calloc(count, sizeof(Buffer));
    if (!inputs)
        return 1;
    for (int i = 0; i < count; i++) {
        FILE *f = fopen(argv[i + 4], "rb");
        if (!f || fseek(f, 0, SEEK_END))
            return 1;
        long n = ftell(f);
        if (n <= 0 || n > UINT32_MAX)
            return 1;
        rewind(f);
        inputs[i] = (Buffer){malloc(n), (size_t)n, 0};
        if (!inputs[i].data || fread(inputs[i].data, 1, n, f) != (size_t)n)
            return 1;
        fclose(f);
        Buffer a = render(inputs[i]), b = render(inputs[i]);
        if (!a.len || a.len != b.len || memcmp(a.data, b.data, a.len))
            return 1;
        char path[32];
        snprintf(path, sizeof(path), "%d.html", i);
        f = fopen(path, "wb");
        if (!f || fwrite(a.data, 1, a.len, f) != a.len || fclose(f))
            return 1;
        free(a.data);
        free(b.data);
    }
    uint64_t start = now();
    while (now() - start < warmup)
        pass(inputs, count);
    printf("[");
    for (int i = 0; i < samples; i++) {
        start = now();
        uint64_t elapsed, passes = 0;
        do {
            pass(inputs, count);
            passes++;
            elapsed = now() - start;
        } while (elapsed < 30000000);
        printf("%s%llu", i ? "," : "", (unsigned long long)(elapsed / passes));
    }
    puts("]");
    for (int i = 0; i < count; i++)
        free(inputs[i].data);
    free(inputs);
}
