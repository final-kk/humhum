#pragma once

#include "shm_layout.hpp"

#include <juce_audio_basics/juce_audio_basics.h>
#include <juce_audio_processors/juce_audio_processors.h>
#include <juce_core/juce_core.h>
#include <juce_events/juce_events.h>
#include <juce_gui_basics/juce_gui_basics.h>

#include <windows.h>

#include <array>
#include <atomic>
#include <functional>
#include <memory>
#include <string>
#include <thread>
#include <vector>

namespace humhum_worker {

class WorkerPlayHead final : public juce::AudioPlayHead {
public:
    void update(double newBpm, int64_t samplePos, double ppqPos, bool playing, double sampleRate);
    juce::Optional<PositionInfo> getPosition() const override;

private:
    double bpm = 120.0;
    int64_t timeInSamples = 0;
    double ppqPosition = 0.0;
    bool isPlaying = false;
    double sr = 48000.0;
};

struct PluginSlotRuntime {
    struct BusChannels { int first = 0; int count = 0; };
    std::array<BusChannels, humhum_ipc::MAX_AUDIO_BUSES> inputs{}, outputs{};
    std::unique_ptr<juce::AudioPluginInstance> instance;
    std::unique_ptr<juce::DocumentWindow> editorWindow;
    std::unique_ptr<WorkerPlayHead> playHead;
    juce::AudioBuffer<float> audioBuf;
    std::vector<float*> channelPtrs;
    std::vector<juce::AudioBuffer<float>> blockViews;
    juce::MidiBuffer midiBuf;
    bool currentOffline = false;
    int totalInChannels = 0;
    int totalOutChannels = 2;
    std::atomic<bool> inFlight{false};
};

class PluginRack {
public:
    explicit PluginRack(juce::File editorFile);
    ~PluginRack();

    PluginRack(const PluginRack&) = delete;
    PluginRack& operator=(const PluginRack&) = delete;

    juce::String handleControlJson(
        const juce::String& requestJson,
        bool scanOnly,
        const std::function<void(const juce::String&)>& sendProgress,
        bool& outShouldShutdown);
    void shutdownAll();

private:
    juce::var handleHandshake(const juce::var& obj);
    juce::var handleScanPlugins(const juce::var& obj);
    juce::var handleLoadPlugin(const juce::var& obj, const std::function<void()>& onModuleInitialized);
    juce::var handleUnloadPlugin(const juce::var& obj);
    juce::var handleGetStateChunk(const juce::var& obj);
    juce::var handleSetStateChunk(const juce::var& obj);
    juce::var handleListPrograms(const juce::var& obj);
    juce::var handlePrepareInstrument(const juce::var& obj);
    juce::var handleDeliverEditorFile(const juce::var& obj);
    juce::var handleListParameters(const juce::var& obj);
    juce::var handleSetParameter(const juce::var& obj);
    juce::var handleOpenEditor(const juce::var& obj);
    juce::var handleCloseEditor(const juce::var& obj);
    juce::var handleResetPlugin(const juce::var& obj);

    template <typename Fn>
    auto runOnMessageThreadSync(Fn&& fn) -> decltype(fn());

    uint32_t slotLimit() const noexcept {
        return shmHeader != nullptr ? shmMaxSlots : static_cast<uint32_t>(humhum_ipc::MAX_VST3_SLOTS);
    }

    humhum_ipc::ShmPluginSlot* shmSlotAt(size_t idx) noexcept {
        return (shmSlots != nullptr && idx < shmMaxSlots) ? &shmSlots[idx] : nullptr;
    }

    void audioThreadLoop();
    void processShmSlot(size_t slotIdx, humhum_ipc::ShmPluginSlot& shmSlot);
    void unloadSlotInternal(uint32_t slotIdx);
    void stopAudioThreadAndCloseShm();

    juce::AudioPluginFormatManager formatManager;
    juce::File editorTaskFile;
    std::array<PluginSlotRuntime, humhum_ipc::MAX_VST3_SLOTS> slots;

    double currentSampleRate = 48000.0;
    int currentMaxBlockSize = static_cast<int>(humhum_ipc::SHM_MAX_BLOCK_SIZE);

    HANDLE shmHandle = nullptr;
    void* shmBaseView = nullptr;
    humhum_ipc::ShmHeader* shmHeader = nullptr;
    humhum_ipc::ShmPluginSlot* shmSlots = nullptr;
    uint32_t shmMaxSlots = 0;
    HANDLE reqEvent = nullptr;
    HANDLE respEvent = nullptr;
    std::thread audioThread;
    std::atomic<bool> audioStopFlag{false};
    std::atomic<bool> shuttingDown{false};
};

} // namespace humhum_worker
