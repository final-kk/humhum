#pragma once

#include <atomic>
#include <cstddef>
#include <cstdint>

namespace humhum_ipc {

inline constexpr uint32_t SHM_MAGIC = 0x48554D56u; // "HUMV"
inline constexpr uint32_t SHM_PROTOCOL_VERSION = 4u;
inline constexpr size_t MAX_AUDIO_BUSES = 8;
inline constexpr size_t MAX_VST3_SLOTS = 128;
inline constexpr size_t SHM_MAX_BLOCK_SIZE = 512;
inline constexpr size_t SHM_MAX_MIDI_EVENTS = 256;
inline constexpr size_t SHM_MAX_PARAM_EVENTS = 2048;

inline constexpr uint32_t SLOT_STATE_EMPTY = 0u;
inline constexpr uint32_t SLOT_STATE_READY = 1u;
inline constexpr uint32_t SLOT_STATE_FAULTED = 2u;
inline constexpr uint32_t SLOT_STATE_UNLOADING = 3u;

inline constexpr uint32_t FLAG_OFFLINE = 1u << 0;
inline constexpr uint32_t FLAG_PLAYING = 1u << 1;
inline constexpr uint32_t FLAG_FLUSH_TAIL = 1u << 2;

static_assert(std::atomic<uint32_t>::is_always_lock_free, "atomic u32 must be lock-free");
static_assert(std::atomic<int32_t>::is_always_lock_free, "atomic i32 must be lock-free");
static_assert(std::atomic<uint64_t>::is_always_lock_free, "atomic u64 must be lock-free");

struct alignas(64) ShmHeader {
    uint32_t magic;
    uint32_t protocol_version;
    uint32_t max_slots;
    uint32_t max_block_size;
    uint32_t sample_rate;
    uint32_t worker_pid;
    std::atomic<int32_t> active_slot_cmd;
    std::atomic<uint32_t> shutdown_flag;
    std::atomic<uint32_t> worker_waiting;
    std::atomic<uint32_t> host_waiting;
    std::atomic<uint64_t> heartbeat_seq;
    std::atomic<uint64_t> total_processed_blocks;
    uint64_t _pad;
};

static_assert(alignof(ShmHeader) == 64);
static_assert(sizeof(ShmHeader) == 64);
static_assert(offsetof(ShmHeader, magic) == 0);
static_assert(offsetof(ShmHeader, protocol_version) == 4);
static_assert(offsetof(ShmHeader, max_slots) == 8);
static_assert(offsetof(ShmHeader, max_block_size) == 12);
static_assert(offsetof(ShmHeader, sample_rate) == 16);
static_assert(offsetof(ShmHeader, worker_pid) == 20);
static_assert(offsetof(ShmHeader, active_slot_cmd) == 24);
static_assert(offsetof(ShmHeader, shutdown_flag) == 28);
static_assert(offsetof(ShmHeader, worker_waiting) == 32);
static_assert(offsetof(ShmHeader, host_waiting) == 36);
static_assert(offsetof(ShmHeader, heartbeat_seq) == 40);
static_assert(offsetof(ShmHeader, total_processed_blocks) == 48);
static_assert(offsetof(ShmHeader, _pad) == 56);

struct ShmMidiEvent {
    uint32_t sample_offset;
    uint8_t status;
    uint8_t data1;
    uint8_t data2;
    uint8_t _pad;
};

static_assert(sizeof(ShmMidiEvent) == 8);
static_assert(alignof(ShmMidiEvent) == 4);

struct ShmParamEvent {
    uint32_t param_id;
    uint32_t sample_offset;
    float value;
};

static_assert(sizeof(ShmParamEvent) == 12);
static_assert(alignof(ShmParamEvent) == 4);

struct ShmStereoBus {
    float left[SHM_MAX_BLOCK_SIZE];
    float right[SHM_MAX_BLOCK_SIZE];
};
static_assert(sizeof(ShmStereoBus) == 4096);

struct alignas(64) ShmPluginSlot {
    std::atomic<uint32_t> slot_state;
    std::atomic<uint32_t> reported_latency_samples;
    std::atomic<uint32_t> last_process_us;
    uint32_t num_frames;
    std::atomic<uint64_t> req_seq;
    std::atomic<uint64_t> resp_seq;
    uint32_t midi_event_count;
    uint32_t flags;
    double bpm;
    int64_t playhead_sample;
    double playhead_beat;
    ShmMidiEvent midi_events[SHM_MAX_MIDI_EVENTS];
    float in_l[SHM_MAX_BLOCK_SIZE];
    float in_r[SHM_MAX_BLOCK_SIZE];
    float out_l[SHM_MAX_BLOCK_SIZE];
    float out_r[SHM_MAX_BLOCK_SIZE];
    uint32_t parameter_count;
    ShmParamEvent parameters[SHM_MAX_PARAM_EVENTS];
    uint8_t _parameter_pad[60];
    uint32_t input_bus_mask;
    uint32_t output_bus_mask;
    uint8_t _bus_pad[56];
    ShmStereoBus aux_inputs[MAX_AUDIO_BUSES - 1];
    ShmStereoBus aux_outputs[MAX_AUDIO_BUSES - 1];
};

static_assert(alignof(ShmPluginSlot) == 64);
static_assert(offsetof(ShmPluginSlot, input_bus_mask) == 34944);
static_assert(offsetof(ShmPluginSlot, aux_inputs) == 35008);
static_assert(offsetof(ShmPluginSlot, aux_outputs) == 63680);
static_assert(sizeof(ShmPluginSlot) == 92352);
static_assert(offsetof(ShmPluginSlot, slot_state) == 0);
static_assert(offsetof(ShmPluginSlot, reported_latency_samples) == 4);
static_assert(offsetof(ShmPluginSlot, last_process_us) == 8);
static_assert(offsetof(ShmPluginSlot, num_frames) == 12);
static_assert(offsetof(ShmPluginSlot, req_seq) == 16);
static_assert(offsetof(ShmPluginSlot, resp_seq) == 24);
static_assert(offsetof(ShmPluginSlot, midi_event_count) == 32);
static_assert(offsetof(ShmPluginSlot, flags) == 36);
static_assert(offsetof(ShmPluginSlot, bpm) == 40);
static_assert(offsetof(ShmPluginSlot, playhead_sample) == 48);
static_assert(offsetof(ShmPluginSlot, playhead_beat) == 56);
static_assert(offsetof(ShmPluginSlot, midi_events) == 64);
static_assert(offsetof(ShmPluginSlot, in_l) == 2112);
static_assert(offsetof(ShmPluginSlot, in_r) == 4160);
static_assert(offsetof(ShmPluginSlot, out_l) == 6208);
static_assert(offsetof(ShmPluginSlot, out_r) == 8256);
static_assert(offsetof(ShmPluginSlot, parameter_count) == 10304);
static_assert(offsetof(ShmPluginSlot, parameters) == 10308);

struct alignas(64) ShmRegion {
    ShmHeader header;
    ShmPluginSlot slots[MAX_VST3_SLOTS];
};

static_assert(alignof(ShmRegion) == 64);
static_assert(offsetof(ShmRegion, header) == 0);
static_assert(offsetof(ShmRegion, slots) == 64);
static_assert(sizeof(ShmRegion) == 64 + MAX_VST3_SLOTS * sizeof(ShmPluginSlot));

inline constexpr size_t shmRegionByteSize(size_t slotCount) noexcept {
    return sizeof(ShmHeader) + slotCount * sizeof(ShmPluginSlot);
}

static_assert(shmRegionByteSize(1) == 64 + sizeof(ShmPluginSlot));
static_assert(shmRegionByteSize(MAX_VST3_SLOTS) == sizeof(ShmRegion));

} // namespace humhum_ipc
