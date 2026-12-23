// Put in front of src/native/frames_macos.m (build.rs), which sets a flag when something arrives
// and expects a frame loop to read it (dh_frames_take_wake). This window has no such loop: setting
// the flag also calls dh_surfaces_wake (src/wake.rs). Every store is made with no lock held.
#pragma once
#include <stdatomic.h>

void dh_surfaces_wake(void);

#undef atomic_store
#define atomic_store(flag, value)                                                                  \
    do {                                                                                           \
        atomic_store_explicit((flag), (value), memory_order_seq_cst);                              \
        dh_surfaces_wake();                                                                        \
    } while (0)
