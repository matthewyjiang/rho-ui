#pragma once
#include <cstddef>
#include <cstdint>
#include <memory>
#include <new>

struct Output;
struct Latency { size_t requested, limit; };
extern "C" {
Output *rho_audio_open(size_t ahead, Latency *);
bool rho_audio_step(Output *, const int16_t *samples, size_t count, bool draining,
                    size_t *accepted, size_t *presented);
bool rho_audio_close(Output *);
}
