#include "signalsmith-stretch.h"
#include <memory>

using Stretch = signalsmith::stretch::SignalsmithStretch<float>;

// This ABI is only called by the offline asset preparer. No C++ exception may cross it.
extern "C" {
Stretch *hh_stretch_new(int rate, float pitch, int *input_latency, int *output_latency) noexcept {
    try {
        auto s = std::make_unique<Stretch>(0);
        s->presetDefault(2, static_cast<float>(rate));
        s->setTransposeSemitones(pitch);
        *input_latency = s->inputLatency();
        *output_latency = s->outputLatency();
        return s.release();
    } catch (...) { return nullptr; }
}
void hh_stretch_delete(Stretch *s) noexcept { delete s; }
bool hh_stretch_seek(Stretch *s, const float *left, const float *right, int n, double ratio) noexcept {
    try { const float *in[]{left,right}; s->seek(in,n,ratio); return true; }
    catch (...) { return false; }
}
bool hh_stretch_process(Stretch *s, const float *left, const float *right, int n,
                        float *out_l, float *out_r, int m) noexcept {
    try { const float *in[]{left,right}; float *out[]{out_l,out_r}; s->process(in,n,out,m); return true; }
    catch (...) { return false; }
}
}
