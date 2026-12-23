// The C half of src/js_sandbox: a QuickJS runtime whose memory cap is a hard stop.
//
// QuickJS survives a failed allocation only on paths its authors tested; some write through a
// buffer that did not grow. So no failed allocation ever returns into the engine here: it jumps out
// to dh_js_run (JS_SetOutOfMemoryHandler, one of our patches), the VM is dead, and every block it
// held is freed from the list below. Nothing a script does under memory pressure leaks.
//
// Built into build/libquickjs.a by scripts/build-quickjs.sh.

#include <setjmp.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "quickjs.h"

typedef struct Block {
    struct Block *prev, *next;
    size_t size;
    size_t pad; // the data after it stays 16-byte aligned
} Block;

typedef struct DhVm {
    JSRuntime *rt;
    JSContext *ctx;
    Block all; // every live block, circular
    size_t limit; // of live. The engine's own limit counts neither its headers nor half-empty arenas
    size_t live, peak; // bytes, our Block headers included
    jmp_buf out;
    bool armed, dead;
} DhVm;

static void link_block(DhVm *vm, Block *b, size_t size)
{
    b->size = size;
    b->next = vm->all.next;
    b->prev = &vm->all;
    b->next->prev = b;
    vm->all.next = b;
    vm->live += sizeof(Block) + size;
    if (vm->live > vm->peak)
        vm->peak = vm->live;
}

static void unlink_block(DhVm *vm, Block *b)
{
    b->prev->next = b->next;
    b->next->prev = b->prev;
    vm->live -= sizeof(Block) + b->size;
}

static bool fits(DhVm *vm, size_t held, size_t size)
{
    size_t rest = vm->live - held; // without the block being resized
    return size <= vm->limit && rest <= vm->limit - size && sizeof(Block) <= vm->limit - size - rest;
}

static void *vm_malloc(void *opaque, size_t size)
{
    Block *b = fits(opaque, 0, size) ? malloc(sizeof(Block) + size) : NULL;
    if (!b)
        return NULL;
    link_block(opaque, b, size);
    return b + 1;
}

static void *vm_calloc(void *opaque, size_t count, size_t size)
{
    void *p = vm_malloc(opaque, count * size); // js_calloc_rt checked the product
    return p ? memset(p, 0, count * size) : NULL;
}

static void vm_free(void *opaque, void *ptr)
{
    if (!ptr)
        return;
    unlink_block(opaque, (Block *)ptr - 1);
    free((Block *)ptr - 1);
}

static void *vm_realloc(void *opaque, void *ptr, size_t size)
{
    Block *b, *nb;
    size_t old;

    if (!ptr)
        return vm_malloc(opaque, size);
    b = (Block *)ptr - 1;
    old = b->size;
    if (!fits(opaque, sizeof(Block) + old, size))
        return NULL;
    unlink_block(opaque, b);
    nb = realloc(b, sizeof(Block) + size);
    link_block(opaque, nb ? nb : b, nb ? size : old);
    return nb ? nb + 1 : NULL;
}

static size_t vm_usable_size(const void *ptr)
{
    return ptr ? ((const Block *)ptr - 1)->size : 0;
}

static void vm_out_of_memory(void *opaque)
{
    DhVm *vm = opaque;
    if (vm->armed) {
        vm->armed = false;
        vm->dead = true;
        longjmp(vm->out, 1);
    }
}

// Runs fn(ud) with the cap armed: false when it ran out of memory (now or before), and the VM is
// dead: only dh_js_free may be called with it. Frames between here and the engine are skipped, so
// a callback the engine calls must hold nothing it would have to release while it allocates.
bool dh_js_run(DhVm *vm, void (*fn)(void *ud), void *ud)
{
    if (vm->dead)
        return false;
    if (setjmp(vm->out))
        return false;
    vm->armed = true;
    fn(ud);
    vm->armed = false;
    return true;
}

static void add_intrinsics(void *ud)
{
    DhVm *vm = ud;
    JSContext *ctx = vm->ctx = JS_NewContextRaw(vm->rt);
    // the language only: no os, std, bjson, performance, DOMException, base64 or weak references
    if (!ctx || JS_AddIntrinsicBaseObjects(ctx) || JS_AddIntrinsicDate(ctx) || JS_AddIntrinsicEval(ctx) ||
        JS_AddIntrinsicRegExp(ctx) || JS_AddIntrinsicJSON(ctx) || JS_AddIntrinsicProxy(ctx) ||
        JS_AddIntrinsicMapSet(ctx) || JS_AddIntrinsicTypedArrays(ctx) || JS_AddIntrinsicPromise(ctx))
        vm->dead = true;
}

// Frees the VM; returns the bytes the engine itself had not freed (0, unless it was dead).
size_t dh_js_free(DhVm *vm)
{
    size_t left;
    if (!vm)
        return 0;
    if (!vm->dead && vm->rt) {
        if (vm->ctx)
            JS_FreeContext(vm->ctx);
        JS_FreeRuntime(vm->rt);
    }
    left = vm->live;
    while (vm->all.next != &vm->all)
        vm_free(vm, vm->all.next + 1);
    free(vm);
    return left;
}

// A VM with at most mem_limit bytes and stack_size bytes of native stack; interrupt is polled while
// script code or a long built-in runs, and stops it for good when it returns nonzero. NULL when the
// limit is too small for an empty VM.
DhVm *dh_js_new(size_t mem_limit, size_t stack_size, JSInterruptHandler *interrupt, void *opaque)
{
    static const JSMallocFunctions mf = {vm_calloc, vm_malloc, vm_free, vm_realloc, vm_usable_size};
    DhVm *vm = calloc(1, sizeof(DhVm));
    if (!vm)
        return NULL;
    vm->all.next = vm->all.prev = &vm->all;
    vm->limit = mem_limit;
    vm->rt = JS_NewRuntime2(&mf, vm);
    if (!vm->rt) {
        vm->dead = true;
        dh_js_free(vm);
        return NULL;
    }
    JS_SetMemoryLimit(vm->rt, mem_limit);
    JS_SetMaxStackSize(vm->rt, stack_size);
    JS_SetOutOfMemoryHandler(vm->rt, vm_out_of_memory, vm);
    JS_SetInterruptHandler(vm->rt, interrupt, opaque);
    if (!dh_js_run(vm, add_intrinsics, vm) || vm->dead) {
        dh_js_free(vm);
        return NULL;
    }
    return vm;
}

JSContext *dh_js_context(DhVm *vm) { return vm->ctx; }
JSRuntime *dh_js_runtime(DhVm *vm) { return vm->rt; }
size_t dh_js_peak(DhVm *vm) { return vm->peak; }
