#include "plugin_rack.hpp"
#include "editor_file.hpp"
#include "scoped_file_view.hpp"

#include <pluginterfaces/vst/ivsteditcontroller.h>
#include <pluginterfaces/vst/ivstunits.h>
#include <avrt.h>

#include <algorithm>
#include <charconv>
#include <chrono>
#include <cmath>
#include <future>
#include <immintrin.h>
#include <map>
#include <optional>
#include <stdexcept>

namespace humhum_worker {

namespace {

constexpr int CONTROL_PROTOCOL_VERSION = 9;
constexpr int64_t maxPresetBytes = 16 * 1024 * 1024;

juce::String vstString(const Steinberg::Vst::TChar* value) {
    return juce::String(juce::CharPointer_UTF16(
        reinterpret_cast<const juce::CharPointer_UTF16::CharType*>(value)));
}

struct StandardVst3Client final : juce::ExtensionsVisitor {
    void visitVST3Client(const VST3Client& client) override {
        controller = client.getIEditControllerPtr();
        if (preset != nullptr)
            restored = client.setPreset(*preset);
        if (capture != nullptr)
            *capture = client.getPreset();
    }

    Steinberg::Vst::IEditController* controller = nullptr;
    const juce::MemoryBlock* preset = nullptr;
    juce::MemoryBlock* capture = nullptr;
    bool restored = false;
};

struct Vst3AutomationBlock final : juce::ExtensionsVisitor {
    using Point = VST3Client::AutomationPoint;
    juce::AudioBuffer<float>& audio;
    juce::MidiBuffer& midi;
    const Point* points;
    size_t count;
    bool processed = false;

    Vst3AutomationBlock(juce::AudioBuffer<float>& buffer, juce::MidiBuffer& events, const Point* data, size_t size)
        : audio(buffer), midi(events), points(data), count(size) {}

    void visitVST3Client(const VST3Client& client) override {
        processed = client.processWithHostAutomation(audio, midi, points, count);
    }
};

struct ProgramChoice {
    Steinberg::Vst::ParamID paramId;
    Steinberg::Vst::ProgramListID listId;
    int index;
    int stepCount;
    juce::String name;
    juce::String listName;
    juce::HostedAudioProcessorParameter* parameter;
};

std::vector<ProgramChoice> standardPrograms(juce::AudioPluginInstance& instance) {
    namespace vst = Steinberg::Vst;
    StandardVst3Client client;
    instance.getExtensions(client);
    Steinberg::FUnknownPtr<vst::IUnitInfo> units(client.controller);
    if (!units || client.controller == nullptr)
        return {};

    std::vector<ProgramChoice> choices;
    std::map<juce::String, juce::HostedAudioProcessorParameter*> parameters;
    for (auto* parameter : instance.getParameters()) {
        if (auto* hosted = dynamic_cast<juce::HostedAudioProcessorParameter*>(parameter))
            parameters.emplace(hosted->getParameterID(), hosted);
    }
    std::map<vst::UnitID, vst::ProgramListID> unitLists;
    for (int i = 0; i < units->getUnitCount(); ++i) {
        vst::UnitInfo unit{};
        if (units->getUnitInfo(i, unit) == Steinberg::kResultOk)
            unitLists.emplace(unit.id, unit.programListId);
    }
    std::map<vst::ProgramListID, vst::ProgramListInfo> lists;
    for (int i = 0; i < units->getProgramListCount(); ++i) {
        vst::ProgramListInfo list{};
        if (units->getProgramListInfo(i, list) == Steinberg::kResultOk)
            lists.emplace(list.id, list);
    }
    for (int i = 0; i < client.controller->getParameterCount(); ++i) {
        vst::ParameterInfo info{};
        if (client.controller->getParameterInfo(i, info) != Steinberg::kResultOk
            || (info.flags & vst::ParameterInfo::kIsProgramChange) == 0)
            continue;
        const auto parameter = parameters.find(juce::String(static_cast<juce::int64>(info.id)));
        const auto unit = unitLists.find(info.unitId);
        if (parameter == parameters.end() || unit == unitLists.end())
            continue;
        const auto list = lists.find(unit->second);
        if (list == lists.end() || list->second.programCount < 1 || info.stepCount != list->second.programCount - 1)
            continue;
        for (int j = 0; j < list->second.programCount && choices.size() < 16384; ++j) {
            vst::String128 raw{};
            if (units->getProgramName(list->first, j, raw) != Steinberg::kResultOk)
                continue;
            auto name = vstString(raw).trim();
            if (name.isNotEmpty())
                choices.push_back({info.id, list->first, j, info.stepCount, name,
                                   vstString(list->second.name).trim(), parameter->second});
        }
    }
    return choices;
}


struct CheckedStateRestore final : juce::ExtensionsVisitor {
    explicit CheckedStateRestore(const juce::MemoryBlock& bytes) : state(bytes) {}

    void visitVST3Client(const VST3Client& client) override {
        success = client.restoreHostedState(state);
    }

    const juce::MemoryBlock& state;
    bool success = false;
};

bool restoreInstanceState(
    juce::AudioPluginInstance& instance,
    const juce::String& stateFilePath,
    bool strict,
    bool vst3Preset,
    juce::String& outError) {
    if (stateFilePath.isEmpty()) {
        outError = "state_file_path cannot be empty";
        return false;
    }
    const juce::File stateFile(stateFilePath);
    if (!stateFile.existsAsFile()) {
        outError = "plugin state file does not exist: " + stateFilePath;
        return false;
    }
    juce::MemoryBlock bytes;
    if (!stateFile.loadFileAsData(bytes) || static_cast<int64_t>(bytes.getSize()) > maxPresetBytes) {
        outError = "failed to read or oversized plugin state file: " + stateFilePath;
        return false;
    }
    if (vst3Preset && bytes.getSize() < 48) {
        outError = "invalid or oversized VST3 preset";
        return false;
    }

    bool restored = true;
    if (vst3Preset) {
        StandardVst3Client client;
        client.preset = &bytes;
        instance.getExtensions(client);
        restored = client.restored;
    } else if (strict) {
        CheckedStateRestore check(bytes);
        instance.getExtensions(check);
        restored = check.success;
    } else {
        instance.setStateInformation(
            bytes.getData(), static_cast<int>(bytes.getSize()));
    }

    if (!restored) {
        outError = vst3Preset
            ? "VST3 component rejected the preset"
            : "VST3 component rejected or could not decode the prepared state";
        return false;
    }
    return true;
}

bool writeBinaryStateFile(const juce::String& outputFilePath, const juce::MemoryBlock& bytes, juce::String& outError) {
    if (outputFilePath.isEmpty()) {
        outError = "output_file_path cannot be empty";
        return false;
    }
    const juce::File outFile(outputFilePath);
    const auto parent = outFile.getParentDirectory();
    if (parent != juce::File()) {
        (void) parent.createDirectory();
    }
    if (!outFile.replaceWithData(bytes.getData(), bytes.getSize())) {
        outError = "failed to write plugin state file: " + outputFilePath;
        return false;
    }
    return true;
}

bool isCanonicalHexClassId(const juce::String& classId) {
    return classId.length() == 32 && classId.containsOnly("0123456789ABCDEF");
}

bool matchesPluginUidSelector(
    const juce::PluginDescription& candidate,
    const juce::String& requestedPath,
    const juce::String& pluginUid) {
    if (pluginUid.isEmpty()) {
        return true;
    }
    if (juce::String::toHexString(candidate.uniqueId).equalsIgnoreCase(pluginUid) ||
        juce::String::toHexString(candidate.deprecatedUid).equalsIgnoreCase(pluginUid) ||
        candidate.matchesIdentifierString(pluginUid)) {
        return true;
    }
    // For .vst3 bundle directories, fillInPluginDescription records the inner binary path,
    // whereas moduleinfo.json discovery hashes the outer bundle directory path.
    auto bundleDesc = candidate;
    bundleDesc.fileOrIdentifier = juce::File(requestedPath).getFullPathName();
    return bundleDesc.matchesIdentifierString(pluginUid);
}

void configureDefaultBuses(juce::AudioPluginInstance& instance, bool isInstrument) {
    // Prefer a stereo main bus. Optional buses are then negotiated individually so a
    // rejected arrangement does not disable another usable auxiliary port.
    auto layout = instance.getBusesLayout();
    for (int b = 0; b < layout.inputBuses.size(); ++b) {
        if (b == 0 && !isInstrument) {
            layout.inputBuses.getReference(b) = juce::AudioChannelSet::stereo();
        } else {
            layout.inputBuses.getReference(b) = juce::AudioChannelSet::disabled();
        }
    }
    for (int b = 0; b < layout.outputBuses.size(); ++b) {
        if (b == 0) {
            layout.outputBuses.getReference(b) = juce::AudioChannelSet::stereo();
        } else {
            layout.outputBuses.getReference(b) = juce::AudioChannelSet::disabled();
        }
    }
    if (instance.checkBusesLayoutSupported(layout)) {
        instance.setBusesLayout(layout);
    }
    for (const bool input : {true, false}) {
        for (int b = 1; b < std::min(instance.getBusCount(input), static_cast<int>(humhum_ipc::MAX_AUDIO_BUSES)); ++b) {
            if (auto* bus = instance.getBus(input, b)) {
                const auto size = bus->getDefaultLayout().size();
                if (size == 1 || size == 2) {
                    bus->enable(true);
                }
            }
        }
    }
}

juce::var makeOkResponse() {
    auto* obj = new juce::DynamicObject();
    obj->setProperty("status", "ok");
    return juce::var(obj);
}

juce::var makeErrorResponse(const juce::String& message) {
    auto* obj = new juce::DynamicObject();
    obj->setProperty("status", "error");
    obj->setProperty("message", message);
    return juce::var(obj);
}

void collectVst3Entries(const juce::File& dir, std::vector<juce::File>& out) {
    if (!dir.isDirectory()) {
        if (dir.existsAsFile() && dir.hasFileExtension(".vst3")) {
            out.push_back(dir);
        }
        return;
    }
    if (dir.hasFileExtension(".vst3")) {
        out.push_back(dir);
        return;
    }

    juce::Array<juce::File> children;
    dir.findChildFiles(children, juce::File::findFilesAndDirectories, false);
    std::sort(children.begin(), children.end(), [](const juce::File& a, const juce::File& b) {
        return a.getFullPathName() < b.getFullPathName();
    });
    for (const auto& child : children) {
        if (child.hasFileExtension(".vst3")) {
            out.push_back(child);
        } else if (child.isDirectory()) {
            collectVst3Entries(child, out);
        }
    }
}

class EditorHostWindow final : public juce::DocumentWindow {
public:
    EditorHostWindow(const juce::String& title, std::function<void()> onClose)
        : juce::DocumentWindow(
              title,
              juce::Colour(0xff1e293b),
              juce::DocumentWindow::closeButton | juce::DocumentWindow::minimiseButton),
          onCloseCallback(std::move(onClose)) {
        setUsingNativeTitleBar(true);
    }

    void closeButtonPressed() override {
        if (onCloseCallback) {
            onCloseCallback();
        } else {
            setVisible(false);
        }
    }

private:
    std::function<void()> onCloseCallback;
};

std::optional<uint32_t> nativeParameterId(juce::AudioProcessorParameter& parameter) {
    if (auto* hosted = dynamic_cast<juce::HostedAudioProcessorParameter*>(&parameter)) {
        const auto id = hosted->getParameterID().toStdString();
        uint32_t nativeId = 0;
        const auto result = std::from_chars(id.data(), id.data() + id.size(), nativeId);
        if (result.ec == std::errc{} && result.ptr == id.data() + id.size())
            return nativeId;
    }
    return {};
}

juce::var buildParamArray(juce::AudioProcessor& proc, int paramIndex = -1, int offset = 0) {
    juce::Array<juce::var> arr;
    const auto& params = proc.getParameters();
    const int first = paramIndex < 0 ? std::clamp(offset, 0, params.size()) : paramIndex;
    const int count = paramIndex < 0 ? std::min(params.size() - first, 512) : 1;
    const int limit = first + count;
    arr.ensureStorageAllocated(limit - first);
    for (int i = first; i < limit; ++i) {
        auto* p = params.getUnchecked(i);
        auto* pObj = new juce::DynamicObject();
        pObj->setProperty("index", i);
        if (const auto id = nativeParameterId(*p))
            pObj->setProperty("param_id", static_cast<juce::int64>(*id));
        pObj->setProperty("step_count", p->isDiscrete() ? std::max(0, p->getNumSteps() - 1) : 0);
        pObj->setProperty("name", p->getName(64));
        pObj->setProperty("label", p->getLabel());
        pObj->setProperty("value", static_cast<double>(p->getValue()));
        pObj->setProperty("default_value", static_cast<double>(p->getDefaultValue()));
        pObj->setProperty("is_automatable", p->isAutomatable());
        pObj->setProperty("text", p->getCurrentValueAsText());
        arr.add(juce::var(pObj));
    }
    return juce::var(arr);
}

int midiEventLength(uint8_t status) {
    const uint8_t high = status & 0xF0u;
    if (high == 0xC0u || high == 0xD0u) {
        return 2;
    }
    return 3;
}

inline float sanitizeFloat(float v) {
    if (!std::isfinite(v)) {
        return 0.0f;
    }
    if (std::abs(v) < 1.0e-20f) {
        return 0.0f;
    }
    return std::clamp(v, -16.0f, 16.0f);
}

} // namespace

void WorkerPlayHead::update(
    double newBpm, int64_t samplePos, double ppqPos, bool playing, double sampleRate) {
    bpm = newBpm > 0.0 ? newBpm : 120.0;
    timeInSamples = samplePos;
    ppqPosition = ppqPos;
    isPlaying = playing;
    sr = sampleRate > 0.0 ? sampleRate : 48000.0;
}

juce::Optional<juce::AudioPlayHead::PositionInfo> WorkerPlayHead::getPosition() const {
    PositionInfo info;
    info.setBpm(bpm);
    info.setTimeInSamples(timeInSamples);
    info.setTimeInSeconds(sr > 0.0 ? static_cast<double>(timeInSamples) / sr : 0.0);
    info.setPpqPosition(ppqPosition);
    info.setIsPlaying(isPlaying);
    info.setTimeSignature(TimeSignature{4, 4});
    return info;
}

PluginRack::PluginRack(juce::File editorFile) : editorTaskFile(std::move(editorFile)) {
    formatManager.addFormat(new juce::VST3PluginFormat());
}

PluginRack::~PluginRack() {
    shutdownAll();
}

template <typename Fn>
auto PluginRack::runOnMessageThreadSync(Fn&& fn) -> decltype(fn()) {
    using Ret = decltype(fn());
    auto* mm = juce::MessageManager::getInstanceWithoutCreating();
    if (mm == nullptr || mm->isThisTheMessageThread()) {
        return fn();
    }

    auto completion = std::make_shared<std::promise<Ret>>();
    auto result = completion->get_future();
    bool posted = juce::MessageManager::callAsync([completion, task = std::forward<Fn>(fn)]() mutable {
        try {
            completion->set_value(task());
        } catch (...) {
            completion->set_exception(std::current_exception());
        }
    });
    if (!posted) {
        throw std::runtime_error("JUCE message thread rejected the request");
    }
    // The host owns the deadline and can terminate a sandbox that is stuck in plug-in code.
    return result.get();
}

juce::String PluginRack::handleControlJson(
    const juce::String& requestJson,
    bool scanOnly,
    const std::function<void(const juce::String&)>& sendProgress,
    bool& outShouldShutdown) {
    outShouldShutdown = false;
    juce::var parsed;
    auto parseRes = juce::JSON::parse(requestJson, parsed);
    if (parseRes.failed() || !parsed.isObject()) {
        return juce::JSON::toString(makeErrorResponse("invalid JSON request: " + parseRes.getErrorMessage()), true);
    }

    const juce::String op = parsed.getProperty("op", "").toString();
    const auto reqId = parsed.getProperty("request_id", 0);
    juce::var resp;

    try {
        if (scanOnly) {
            outShouldShutdown = true;
            resp = op == "scan_plugins"
                ? handleScanPlugins(parsed)
                : makeErrorResponse("scan Worker only accepts a scan request");
        } else if (op == "ping") {
            resp = makeOkResponse();
        } else if (op == "shutdown") {
            outShouldShutdown = true;
            resp = makeOkResponse();
        } else if (op == "handshake") {
            resp = handleHandshake(parsed);
        } else if (op == "scan_plugins") {
            resp = handleScanPlugins(parsed);
        } else if (op == "load_plugin") {
            const auto onModuleInitialized = [&sendProgress, &reqId]() {
                if (!sendProgress) {
                    return;
                }
                auto* ack = new juce::DynamicObject();
                ack->setProperty("request_id", reqId);
                ack->setProperty("status", "module_initialized");
                sendProgress(juce::JSON::toString(juce::var(ack), true));
            };
            resp = handleLoadPlugin(parsed, onModuleInitialized);
        } else if (op == "unload_plugin") {
            resp = handleUnloadPlugin(parsed);
        } else if (op == "get_state_chunk") {
            resp = handleGetStateChunk(parsed);
        } else if (op == "set_state_chunk") {
            resp = handleSetStateChunk(parsed);
        } else if (op == "list_programs") {
            resp = handleListPrograms(parsed);
        } else if (op == "prepare_instrument") {
            resp = handlePrepareInstrument(parsed);
        } else if (op == "deliver_editor_file") {
            resp = handleDeliverEditorFile(parsed);
        } else if (op == "list_parameters") {
            resp = handleListParameters(parsed);
        } else if (op == "set_parameter") {
            resp = handleSetParameter(parsed);
        } else if (op == "open_editor") {
            resp = handleOpenEditor(parsed);
        } else if (op == "close_editor") {
            resp = handleCloseEditor(parsed);
        } else if (op == "reset_plugin") {
            resp = handleResetPlugin(parsed);
        } else {
            resp = makeErrorResponse("unknown op: " + op);
        }
    } catch (const std::exception& error) {
        resp = makeErrorResponse(juce::String::fromUTF8(error.what()));
    } catch (...) {
        resp = makeErrorResponse("plug-in threw an unknown exception");
    }

    resp.getDynamicObject()->setProperty("request_id", reqId);
    return juce::JSON::toString(resp, true);
}

juce::var PluginRack::handleHandshake(const juce::var& obj) {
    const auto hostVersion = static_cast<int>(obj.getProperty("control_protocol_version", 0));
    if (hostVersion != CONTROL_PROTOCOL_VERSION) {
        return makeErrorResponse("VST3 Worker control protocol version mismatch: host "
            + juce::String(hostVersion) + ", worker " + juce::String(CONTROL_PROTOCOL_VERSION));
    }
    const juce::String shmName = obj.getProperty("shm_name", "").toString();
    const juce::String reqEventName = obj.getProperty("req_event_name", "").toString();
    const juce::String respEventName = obj.getProperty("resp_event_name", "").toString();
    const int sr = static_cast<int>(obj.getProperty("sample_rate", 48000));
    const int block = static_cast<int>(obj.getProperty("max_block_size", 512));
    const int requestedMaxSlots = static_cast<int>(
        obj.getProperty("max_slots", static_cast<int>(humhum_ipc::MAX_VST3_SLOTS)));

    if (shmName.isEmpty() || reqEventName.isEmpty() || respEventName.isEmpty()) {
        return makeErrorResponse("missing SHM or event names in handshake");
    }
    if (requestedMaxSlots < 1 || requestedMaxSlots > static_cast<int>(humhum_ipc::MAX_VST3_SLOTS)) {
        return makeErrorResponse("invalid max_slots in handshake");
    }

    stopAudioThreadAndCloseShm();

    currentSampleRate = static_cast<double>(std::max(8000, sr));
    currentMaxBlockSize = std::clamp(block, 16, static_cast<int>(humhum_ipc::SHM_MAX_BLOCK_SIZE));

    shmHandle = OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, shmName.toWideCharPointer());
    if (shmHandle == nullptr) {
        return makeErrorResponse("OpenFileMappingW failed with error " + juce::String(static_cast<int>(GetLastError())));
    }

    void* headerMapped = MapViewOfFile(shmHandle, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(humhum_ipc::ShmHeader));
    if (headerMapped == nullptr) {
        CloseHandle(shmHandle);
        shmHandle = nullptr;
        return makeErrorResponse("MapViewOfFile failed for SHM header");
    }
    const auto* peekHeader = static_cast<const humhum_ipc::ShmHeader*>(headerMapped);
    const uint32_t headerMagic = peekHeader->magic;
    const uint32_t headerVersion = peekHeader->protocol_version;
    const uint32_t headerSlots = peekHeader->max_slots;
    UnmapViewOfFile(headerMapped);

    if (headerMagic != humhum_ipc::SHM_MAGIC ||
        headerVersion != humhum_ipc::SHM_PROTOCOL_VERSION) {
        stopAudioThreadAndCloseShm();
        return makeErrorResponse("SHM magic or protocol_version mismatch");
    }
    if (headerSlots < 1 || headerSlots > humhum_ipc::MAX_VST3_SLOTS ||
        headerSlots != static_cast<uint32_t>(requestedMaxSlots)) {
        stopAudioThreadAndCloseShm();
        return makeErrorResponse("SHM max_slots mismatch or out of range");
    }

    void* mapped = MapViewOfFile(
        shmHandle,
        FILE_MAP_ALL_ACCESS,
        0,
        0,
        humhum_ipc::shmRegionByteSize(headerSlots));
    if (mapped == nullptr) {
        stopAudioThreadAndCloseShm();
        return makeErrorResponse("MapViewOfFile failed");
    }
    shmBaseView = mapped;
    shmHeader = static_cast<humhum_ipc::ShmHeader*>(mapped);
    shmSlots = reinterpret_cast<humhum_ipc::ShmPluginSlot*>(
        static_cast<uint8_t*>(mapped) + sizeof(humhum_ipc::ShmHeader));
    shmMaxSlots = headerSlots;

    reqEvent = OpenEventW(EVENT_ALL_ACCESS, FALSE, reqEventName.toWideCharPointer());
    respEvent = OpenEventW(EVENT_ALL_ACCESS, FALSE, respEventName.toWideCharPointer());
    if (reqEvent == nullptr || respEvent == nullptr) {
        stopAudioThreadAndCloseShm();
        return makeErrorResponse("OpenEventW failed for req/resp event");
    }

    const uint32_t pid = static_cast<uint32_t>(GetCurrentProcessId());
    shmHeader->worker_pid = pid;

    audioStopFlag.store(false, std::memory_order_release);
    audioThread = std::thread([this]() { audioThreadLoop(); });

    auto* resp = new juce::DynamicObject();
    resp->setProperty("status", "handshake_ack");
    resp->setProperty("control_protocol_version", CONTROL_PROTOCOL_VERSION);
    resp->setProperty("worker_pid", static_cast<int64_t>(pid));
    return juce::var(resp);
}

juce::var PluginRack::handleScanPlugins(const juce::var& obj) {
    auto* pathsArr = obj.getProperty("search_paths", {}).getArray();
    std::vector<juce::File> searchDirs;
    if (pathsArr != nullptr) {
        for (const auto& item : *pathsArr) {
            const auto p = item.toString().trim();
            if (p.isNotEmpty()) {
                searchDirs.emplace_back(p);
            }
        }
    }

    return runOnMessageThreadSync([&]() -> juce::var {
        std::vector<juce::File> vst3Files;
        for (const auto& dir : searchDirs) {
            if (dir.exists()) {
                collectVst3Entries(dir, vst3Files);
            }
        }

        // Deduplicate by full path
        std::sort(vst3Files.begin(), vst3Files.end(), [](const juce::File& a, const juce::File& b) {
            return a.getFullPathName() < b.getFullPathName();
        });
        vst3Files.erase(
            std::unique(vst3Files.begin(), vst3Files.end(), [](const juce::File& a, const juce::File& b) {
                return a.getFullPathName().equalsIgnoreCase(b.getFullPathName());
            }),
            vst3Files.end());

        auto* vst3Fmt = formatManager.getNumFormats() > 0 ? formatManager.getFormat(0) : nullptr;
        if (vst3Fmt == nullptr) {
            return makeErrorResponse("VST3PluginFormat not registered");
        }

        juce::Array<juce::var> outPlugins;
        for (const auto& file : vst3Files) {
            juce::OwnedArray<juce::PluginDescription> descs;
            vst3Fmt->findAllTypesForFile(descs, file.getFullPathName());
            for (const auto* desc : descs) {
                if (desc == nullptr) {
                    continue;
                }
                auto* dObj = new juce::DynamicObject();
                dObj->setProperty("plugin_id", desc->createIdentifierString());
                dObj->setProperty("plugin_uid", juce::String::toHexString(desc->uniqueId));
                dObj->setProperty("class_id", desc->vst3ClassId);
                dObj->setProperty("name", desc->name);
                dObj->setProperty("vendor", desc->manufacturerName);
                dObj->setProperty("category", desc->category);
                dObj->setProperty("version", desc->version);
                dObj->setProperty("path", desc->fileOrIdentifier);
                dObj->setProperty("is_instrument", desc->isInstrument);
                dObj->setProperty("num_inputs", desc->numInputChannels);
                dObj->setProperty("num_outputs", desc->numOutputChannels);
                outPlugins.add(juce::var(dObj));
            }
        }

        auto* resp = new juce::DynamicObject();
        resp->setProperty("status", "scanned_plugins");
        resp->setProperty("plugins", juce::var(outPlugins));
        return juce::var(resp);
    });
}

static juce::var prepareBusBuffers(PluginSlotRuntime& slot, int currentMaxBlockSize) {
    slot.totalInChannels = std::max(0, slot.instance->getTotalNumInputChannels());
    slot.totalOutChannels = std::max(1, slot.instance->getTotalNumOutputChannels());
    const int bufChans = std::max({2, slot.totalInChannels, slot.totalOutChannels});
    slot.audioBuf.setSize(bufChans, currentMaxBlockSize, false, true, false);
    slot.channelPtrs.resize(static_cast<size_t>(bufChans));
    for (int c = 0; c < bufChans; ++c) {
        slot.channelPtrs[static_cast<size_t>(c)] = slot.audioBuf.getWritePointer(c);
    }
    // JUCE allocates the pointer table for external views on wide processors. Build views
    // for every legal quantum while the slot is stopped, including loop-boundary splits.
    slot.blockViews.clear();
    slot.blockViews.reserve(static_cast<size_t>(currentMaxBlockSize));
    for (int size = 1; size <= currentMaxBlockSize; ++size)
        slot.blockViews.emplace_back(slot.channelPtrs.data(), bufChans, size);
    auto* buses = new juce::DynamicObject();
    for (const bool input : {true, false}) {
        auto& offsets = input ? slot.inputs : slot.outputs;
        offsets.fill({});
        juce::Array<juce::var> descriptions;
        for (int b = 0; b < slot.instance->getBusCount(input); ++b) {
            const auto* bus = slot.instance->getBus(input, b);
            const int channels = bus->getNumberOfChannels();
            const bool supported = b < static_cast<int>(offsets.size()) && bus->isEnabled() && channels >= 1 && channels <= 2;
            if (supported) offsets[static_cast<size_t>(b)] = { bus->getChannelIndexInProcessBlockBuffer(0), channels };
            auto* item = new juce::DynamicObject();
            item->setProperty("index", b);
            item->setProperty("name", bus->getName());
            item->setProperty("channels", bus->isEnabled() ? channels : bus->getDefaultLayout().size());
            item->setProperty("enabled", supported);
            descriptions.add(juce::var(item));
        }
        buses->setProperty(input ? "inputs" : "outputs", descriptions);
    }

    return juce::var(buses);
}

juce::var PluginRack::handleLoadPlugin(
    const juce::var& obj,
    const std::function<void()>& onModuleInitialized) {
    const int slotIdxInt = static_cast<int>(obj.getProperty("slot_idx", -1));
    if (slotIdxInt < 0 || static_cast<uint32_t>(slotIdxInt) >= slotLimit()) {
        return makeErrorResponse("slot_idx out of bounds");
    }
    const uint32_t slotIdx = static_cast<uint32_t>(slotIdxInt);
    const juce::String pluginPath = obj.getProperty("plugin_path", "").toString();
    const juce::String pluginUid = obj.getProperty("plugin_uid", "").toString();
    const juce::String classId = obj.getProperty("class_id", "").toString();
    const juce::String expectedVersion = obj.getProperty("expected_version", "").toString();
    const bool isOffline = static_cast<bool>(obj.getProperty("is_offline", false));
    const juce::var initialState = obj.getProperty("initial_state", juce::var{});
    const bool hasInitialState = initialState.isObject();

    if (pluginPath.isEmpty()) {
        return makeErrorResponse("plugin_path cannot be empty");
    }

    return runOnMessageThreadSync([&]() -> juce::var {
        const auto loadStart = std::chrono::steady_clock::now();
        auto* vst3Fmt = formatManager.getNumFormats() > 0 ? formatManager.getFormat(0) : nullptr;
        if (vst3Fmt == nullptr) {
            return makeErrorResponse("VST3PluginFormat not registered");
        }

        std::unique_ptr<juce::AudioPluginInstance> instance;
        juce::PluginDescription actual;
        juce::String errMsg;

        if (classId.isNotEmpty()) {
            // Fast path: directly instantiate by canonical 32-hex VST3 Class ID without
            // running findAllTypesForFile (which otherwise loads, initializes, terminates,
            // and FreeLibrary-unloads monolithic VST3 modules like Kontakt before reloading).
            if (!juce::File(pluginPath).exists()) {
                return makeErrorResponse("no VST3 plugins found in path: " + pluginPath);
            }
            if (!isCanonicalHexClassId(classId)) {
                return makeErrorResponse("VST3 component selector does not match any component in the module");
            }

            juce::PluginDescription directDesc;
            directDesc.pluginFormatName = "VST3";
            directDesc.fileOrIdentifier = pluginPath;
            directDesc.vst3ClassId = classId;

            instance = formatManager.createPluginInstance(
                directDesc, currentSampleRate, currentMaxBlockSize, errMsg);
            if (instance == nullptr) {
                // Only inspect the module catalog on failure so diagnostics remain exact
                // without adding any work to normal plugin loads.
                juce::OwnedArray<juce::PluginDescription> descs;
                vst3Fmt->findAllTypesForFile(descs, pluginPath);
                if (descs.isEmpty()) {
                    return makeErrorResponse("no VST3 plugins found in path: " + pluginPath);
                }
                int matchedCount = 0;
                for (const auto* candidate : descs) {
                    if (candidate->vst3ClassId == classId &&
                        matchesPluginUidSelector(*candidate, pluginPath, pluginUid)) {
                        ++matchedCount;
                    }
                }
                if (matchedCount == 0) {
                    return makeErrorResponse("VST3 component selector does not match any component in the module");
                }
                if (matchedCount > 1) {
                    return makeErrorResponse("VST3 component selector is ambiguous within this module");
                }
                return makeErrorResponse("createPluginInstance failed: " + errMsg);
            }

            instance->fillInPluginDescription(actual);
            if (actual.vst3ClassId != classId) {
                return makeErrorResponse("VST3 factory instantiated a different component");
            }
            if (!matchesPluginUidSelector(actual, pluginPath, pluginUid)) {
                return makeErrorResponse("VST3 component selector does not match any component in the module");
            }
        } else {
            juce::OwnedArray<juce::PluginDescription> descs;
            vst3Fmt->findAllTypesForFile(descs, pluginPath);
            if (descs.isEmpty()) {
                return makeErrorResponse("no VST3 plugins found in path: " + pluginPath);
            }

            const juce::PluginDescription* chosen = nullptr;
            for (const auto* candidate : descs) {
                if (!matchesPluginUidSelector(*candidate, pluginPath, pluginUid)) {
                    continue;
                }
                if (chosen != nullptr) {
                    return makeErrorResponse("VST3 component selector is ambiguous within this module");
                }
                chosen = candidate;
            }
            if (chosen == nullptr) {
                return makeErrorResponse("VST3 component selector does not match any component in the module");
            }

            instance = formatManager.createPluginInstance(
                *chosen, currentSampleRate, currentMaxBlockSize, errMsg);
            if (instance == nullptr) {
                return makeErrorResponse("createPluginInstance failed: " + errMsg);
            }

            instance->fillInPluginDescription(actual);
            if (actual.vst3ClassId != chosen->vst3ClassId) {
                return makeErrorResponse("VST3 factory instantiated a different component");
            }
        }

        if (expectedVersion.isNotEmpty() && actual.version != expectedVersion) {
            return makeErrorResponse(
                "VST3 Worker loaded unexpected identity " + actual.vst3ClassId + " version " + actual.version);
        }

        configureDefaultBuses(*instance, actual.isInstrument);
        instance->setNonRealtime(isOffline);

        int64_t workerLoadMs = std::max<int64_t>(
            0,
            std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - loadStart)
                .count());
        int64_t workerSetStateMs = 0;

        if (hasInitialState) {
            // Signal the host that LoadLibrary/InitDll/IComponent::initialize completed so
            // cross-process init gates can release before heavy sample streaming begins.
            if (onModuleInitialized) {
                onModuleInitialized();
            }

            const auto stateStart = std::chrono::steady_clock::now();
            const juce::String stateFilePath = initialState.getProperty("state_file_path", "").toString();
            const bool strict = static_cast<bool>(initialState.getProperty("strict", false));
            const bool vst3Preset = static_cast<bool>(initialState.getProperty("vst3_preset", false));
            juce::String stateErr;
            if (!restoreInstanceState(*instance, stateFilePath, strict, vst3Preset, stateErr)) {
                return makeErrorResponse(stateErr);
            }
            instance->prepareToPlay(currentSampleRate, currentMaxBlockSize);
            workerSetStateMs = std::max<int64_t>(
                0,
                std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::steady_clock::now() - stateStart)
                    .count());
        } else {
            const auto prepStart = std::chrono::steady_clock::now();
            instance->prepareToPlay(currentSampleRate, currentMaxBlockSize);
            workerLoadMs += std::max<int64_t>(
                0,
                std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::steady_clock::now() - prepStart)
                    .count());
        }

        unloadSlotInternal(slotIdx);
        auto& slot = slots[slotIdx];
        slot.playHead = std::make_unique<WorkerPlayHead>();
        instance->setPlayHead(slot.playHead.get());

        slot.midiBuf.ensureSize(8192);
        slot.currentOffline = isOffline;
        slot.instance = std::move(instance);
        const auto buses = prepareBusBuffers(slot, currentMaxBlockSize);

        const uint32_t latency = static_cast<uint32_t>(std::max(0, slot.instance->getLatencySamples()));
        if (auto* shmSlot = shmSlotAt(slotIdx)) {
            shmSlot->reported_latency_samples.store(latency, std::memory_order_release);
            shmSlot->slot_state.store(humhum_ipc::SLOT_STATE_READY, std::memory_order_release);
        }

        auto* resp = new juce::DynamicObject();
        resp->setProperty("status", "loaded_plugin");
        resp->setProperty("scoped_file_reads", static_cast<int64_t>(scopedFileReadCount()));
        resp->setProperty("class_id", actual.vst3ClassId);
        resp->setProperty("version", actual.version);
        resp->setProperty("slot_idx", static_cast<int>(slotIdx));
        resp->setProperty("latency_samples", static_cast<int64_t>(latency));
        resp->setProperty("num_inputs", slot.totalInChannels);
        resp->setProperty("num_outputs", slot.totalOutChannels);
        resp->setProperty("buses", juce::var(buses));
        resp->setProperty("accepts_midi", slot.instance->acceptsMidi());
        resp->setProperty("produces_midi", slot.instance->producesMidi());
        resp->setProperty("worker_load_ms", workerLoadMs);
        resp->setProperty("worker_set_state_ms", workerSetStateMs);
        return juce::var(resp);
    });
}

juce::var PluginRack::handleUnloadPlugin(const juce::var& obj) {
    const int slotIdxInt = static_cast<int>(obj.getProperty("slot_idx", -1));
    if (slotIdxInt < 0 || static_cast<uint32_t>(slotIdxInt) >= slotLimit()) {
        return makeErrorResponse("slot_idx out of bounds");
    }
    const uint32_t slotIdx = static_cast<uint32_t>(slotIdxInt);

    return runOnMessageThreadSync([&]() -> juce::var {
        unloadSlotInternal(slotIdx);
        return makeOkResponse();
    });
}

void PluginRack::unloadSlotInternal(uint32_t slotIdx) {
    if (auto* shmSlot = shmSlotAt(slotIdx)) {
        shmSlot->slot_state.store(humhum_ipc::SLOT_STATE_UNLOADING, std::memory_order_seq_cst);
    }

    auto& slot = slots[slotIdx];
    while (slot.inFlight.load(std::memory_order_acquire)) {
        _mm_pause();
    }

    if (slot.editorWindow != nullptr) {
        slot.editorWindow->setVisible(false);
        slot.editorWindow->clearContentComponent();
        slot.editorWindow.reset();
    }

    if (slot.instance != nullptr) {
        slot.instance->setPlayHead(nullptr);
        slot.instance->releaseResources();
        slot.instance.reset();
    }
    slot.playHead.reset();

    if (auto* shmSlot = shmSlotAt(slotIdx)) {
        shmSlot->reported_latency_samples.store(0, std::memory_order_release);
        shmSlot->slot_state.store(humhum_ipc::SLOT_STATE_EMPTY, std::memory_order_release);
    }
}

juce::var PluginRack::handleGetStateChunk(const juce::var& obj) {
    const int slotIdxInt = static_cast<int>(obj.getProperty("slot_idx", -1));
    if (slotIdxInt < 0 || static_cast<uint32_t>(slotIdxInt) >= slotLimit()) {
        return makeErrorResponse("slot_idx out of bounds");
    }
    const uint32_t slotIdx = static_cast<uint32_t>(slotIdxInt);
    const juce::String outputPath = obj.getProperty("output_file_path", "").toString();
    if (outputPath.isEmpty()) {
        return makeErrorResponse("output_file_path cannot be empty");
    }

    return runOnMessageThreadSync([&]() -> juce::var {
        auto& slot = slots[slotIdx];
        if (slot.instance == nullptr) {
            return makeErrorResponse("slot has no loaded plugin");
        }
        juce::MemoryBlock mb;
        if (static_cast<bool>(obj.getProperty("vst3_preset", false))) {
            StandardVst3Client client;
            client.capture = &mb;
            slot.instance->getExtensions(client);
            if (mb.getSize() < 48 || mb.getSize() > maxPresetBytes)
                return makeErrorResponse("component returned an invalid or oversized VST3 preset");
        } else {
            slot.instance->getStateInformation(mb);
        }
        juce::String writeErr;
        if (!writeBinaryStateFile(outputPath, mb, writeErr)) {
            return makeErrorResponse(writeErr);
        }
        const uint32_t latency = static_cast<uint32_t>(std::max(0, slot.instance->getLatencySamples()));
        if (auto* shmSlot = shmSlotAt(slotIdx)) {
            shmSlot->reported_latency_samples.store(latency, std::memory_order_release);
        }

        auto* resp = new juce::DynamicObject();
        resp->setProperty("status", "state_chunk");
        resp->setProperty("slot_idx", static_cast<int>(slotIdx));
        resp->setProperty("byte_len", static_cast<int64_t>(mb.getSize()));
        resp->setProperty("latency_samples", static_cast<int64_t>(latency));
        return juce::var(resp);
    });
}

juce::var PluginRack::handleSetStateChunk(const juce::var& obj) {
    const int slotIdxInt = static_cast<int>(obj.getProperty("slot_idx", -1));
    if (slotIdxInt < 0 || static_cast<uint32_t>(slotIdxInt) >= slotLimit()) {
        return makeErrorResponse("slot_idx out of bounds");
    }
    const uint32_t slotIdx = static_cast<uint32_t>(slotIdxInt);
    const juce::String stateFilePath = obj.getProperty("state_file_path", "").toString();
    const bool strict = static_cast<bool>(obj.getProperty("strict", false));
    const bool vst3Preset = static_cast<bool>(obj.getProperty("vst3_preset", false));

    return runOnMessageThreadSync([&]() -> juce::var {
        const auto stateStart = std::chrono::steady_clock::now();
        auto& slot = slots[slotIdx];
        if (slot.instance == nullptr) {
            return makeErrorResponse("slot has no loaded plugin");
        }

        // Briefly pause audio processing of this slot while restoring state chunk safely
        if (auto* shmSlot = shmSlotAt(slotIdx)) {
            shmSlot->slot_state.store(
                humhum_ipc::SLOT_STATE_UNLOADING, std::memory_order_seq_cst);
            while (slot.inFlight.load(std::memory_order_acquire)) {
                _mm_pause();
            }
        }

        juce::String stateErr;
        const bool restored = restoreInstanceState(*slot.instance, stateFilePath, strict, vst3Preset, stateErr);
        slot.instance->prepareToPlay(currentSampleRate, currentMaxBlockSize);

        const auto buses = prepareBusBuffers(slot, currentMaxBlockSize);
        const uint32_t latency = static_cast<uint32_t>(std::max(0, slot.instance->getLatencySamples()));
        if (auto* shmSlot = shmSlotAt(slotIdx)) {
            shmSlot->reported_latency_samples.store(latency, std::memory_order_release);
            shmSlot->slot_state.store(
                humhum_ipc::SLOT_STATE_READY, std::memory_order_release);
        }

        if (!restored) {
            return makeErrorResponse(stateErr);
        }
        const int64_t workerSetStateMs = std::max<int64_t>(
            0,
            std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - stateStart)
                .count());
        auto* resp = new juce::DynamicObject();
        resp->setProperty("status", "state_chunk");
        resp->setProperty("slot_idx", static_cast<int>(slotIdx));
        resp->setProperty("buses", buses);
        resp->setProperty("latency_samples", static_cast<int64_t>(latency));
        resp->setProperty("worker_set_state_ms", workerSetStateMs);
        return juce::var(resp);
    });
}

juce::var PluginRack::handleListPrograms(const juce::var& obj) {
    if (static_cast<int>(obj.getProperty("slot_idx", -1)) != 0)
        return makeErrorResponse("program enumeration requires offline slot 0");
    return runOnMessageThreadSync([&]() -> juce::var {
        auto& slot = slots[0];
        if (slot.instance == nullptr || !slot.currentOffline || slot.editorWindow != nullptr)
            return makeErrorResponse("program enumeration requires an offline plugin with no open editor");
        juce::Array<juce::var> entries;
        for (const auto& choice : standardPrograms(*slot.instance)) {
            auto* entry = new juce::DynamicObject();
            entry->setProperty("param_id", static_cast<juce::int64>(choice.paramId));
            entry->setProperty("list_id", choice.listId);
            entry->setProperty("index", choice.index);
            entry->setProperty("name", choice.name);
            entry->setProperty("list_name", choice.listName);
            entries.add(juce::var(entry));
        }
        auto* response = new juce::DynamicObject();
        response->setProperty("status", "programs");
        response->setProperty("programs", juce::var(entries));
        return juce::var(response);
    });
}

juce::var PluginRack::handlePrepareInstrument(const juce::var& obj) {
    if (static_cast<int>(obj.getProperty("slot_idx", -1)) != 0)
        return makeErrorResponse("instrument preparation requires offline slot 0");
    const auto selection = obj.getProperty("selection", juce::var{});
    const juce::String outputPath = obj.getProperty("output_file_path", "").toString();
    if (outputPath.isEmpty())
        return makeErrorResponse("output_file_path cannot be empty");
    return runOnMessageThreadSync([&]() -> juce::var {
        auto& slot = slots[0];
        if (slot.instance == nullptr || !slot.currentOffline || slot.editorWindow != nullptr)
            return makeErrorResponse("instrument preparation requires an offline plugin with no open editor");
        auto& instance = *slot.instance;
        // These operations run in a one-shot Worker. Disable its shared-memory slot
        // while the message thread applies a preset or delivers a parameter block.
        if (auto* shmSlot = shmSlotAt(0)) {
            shmSlot->slot_state.store(humhum_ipc::SLOT_STATE_UNLOADING, std::memory_order_seq_cst);
            while (slot.inFlight.load(std::memory_order_acquire))
                _mm_pause();
        }
        const auto kind = selection.getProperty("kind", "").toString();
        if (kind == "program") {
            const auto param = static_cast<juce::int64>(selection.getProperty("param_id", -1));
            const int list = static_cast<int>(selection.getProperty("list_id", -1));
            const int index = static_cast<int>(selection.getProperty("index", -1));
            const auto name = selection.getProperty("name", "").toString();
            const auto choices = standardPrograms(instance);
            const auto program = std::find_if(choices.begin(), choices.end(), [&](const auto& choice) {
                return choice.paramId == param && choice.listId == list && choice.index == index && choice.name == name;
            });
            if (program == choices.end())
                return makeErrorResponse("program list changed; search for the instrument again");
            const auto normalized = static_cast<float>(index) / static_cast<float>(std::max(1, program->stepCount));
            program->parameter->setValueNotifyingHost(normalized);
            juce::AudioBuffer<float> buffer(std::max({1, instance.getTotalNumInputChannels(),
                                                       instance.getTotalNumOutputChannels()}),
                                           currentMaxBlockSize);
            buffer.clear();
            juce::MidiBuffer midi;
            if (instance.isUsingDoublePrecision()) {
                juce::AudioBuffer<double> doubleBuffer(buffer.getNumChannels(), buffer.getNumSamples());
                doubleBuffer.clear();
                instance.processBlock(doubleBuffer, midi);
            } else {
                instance.processBlock(buffer, midi);
            }
        } else if (kind == "preset") {
            const juce::File path(selection.getProperty("path", "").toString());
            juce::MemoryBlock content;
            if (!path.existsAsFile() || path.getSize() < 48 || path.getSize() > maxPresetBytes
                || !path.loadFileAsData(content) || content.getSize() > maxPresetBytes)
                return makeErrorResponse("invalid or oversized VST3 preset");
            StandardVst3Client client;
            client.preset = &content;
            instance.getExtensions(client);
            if (!client.restored)
                return makeErrorResponse("VST3 component rejected the preset");
        } else {
            return makeErrorResponse("unknown instrument preparation kind");
        }
        // getStateInformation flushes queued controller changes before capturing
        // component state. The client consumes this snapshot, not the staging slot.
        juce::MemoryBlock state;
        instance.getStateInformation(state);
        if (state.isEmpty() || state.getSize() > maxPresetBytes)
            return makeErrorResponse("VST3 component returned empty or oversized state");
        juce::String writeErr;
        if (!writeBinaryStateFile(outputPath, state, writeErr)) {
            return makeErrorResponse(writeErr);
        }
        auto* response = new juce::DynamicObject();
        response->setProperty("status", "state_chunk");
        response->setProperty("slot_idx", 0);
        response->setProperty("byte_len", static_cast<int64_t>(state.getSize()));
        response->setProperty("latency_samples", std::max(0, instance.getLatencySamples()));
        return juce::var(response);
    });
}

juce::var PluginRack::handleDeliverEditorFile(const juce::var& obj) {
    if (static_cast<int>(obj.getProperty("slot_idx", -1)) != 0 || editorTaskFile == juce::File{}) {
        return makeErrorResponse("editor file delivery requires a one-shot Worker and slot 0");
    }
    const auto file = std::exchange(editorTaskFile, juce::File{});
    return runOnMessageThreadSync([&]() -> juce::var {
        auto& slot = slots[0];
        if (slot.instance == nullptr || !slot.currentOffline || slot.editorWindow != nullptr) {
            return makeErrorResponse("editor file delivery requires an offline plugin with no open editor");
        }
        const auto result = deliverEditorFile(*slot.instance, file);
        return result.wasOk() ? makeOkResponse() : makeErrorResponse(result.getErrorMessage());
    });
}

juce::var PluginRack::handleListParameters(const juce::var& obj) {
    const int slotIdxInt = static_cast<int>(obj.getProperty("slot_idx", -1));
    if (slotIdxInt < 0 || static_cast<uint32_t>(slotIdxInt) >= slotLimit()) {
        return makeErrorResponse("slot_idx out of bounds");
    }
    const uint32_t slotIdx = static_cast<uint32_t>(slotIdxInt);
    const auto requestedIndex = obj.getProperty("param_index", juce::var{});
    const auto requestedId = obj.getProperty("param_id", juce::var{});
    const int paramIndex = requestedIndex.isVoid() ? -1 : static_cast<int>(requestedIndex);

    return runOnMessageThreadSync([&]() -> juce::var {
        auto& slot = slots[slotIdx];
        if (slot.instance == nullptr) {
            return makeErrorResponse("slot has no loaded plugin");
        }
        if (!requestedIndex.isVoid() && (paramIndex < 0 || paramIndex >= slot.instance->getParameters().size())) {
            return makeErrorResponse("param_index out of bounds");
        }
        auto* resp = new juce::DynamicObject();
        resp->setProperty("status", "parameters");
        const auto& parameters = slot.instance->getParameters();
        const auto total = parameters.size();
        if (!requestedId.isVoid()) {
            const auto id = static_cast<juce::int64>(requestedId);
            int index = 0;
            while (index < total && nativeParameterId(*parameters.getUnchecked(index)) != id)
                ++index;
            resp->setProperty("params", index < total ? buildParamArray(*slot.instance, index) : juce::var(juce::Array<juce::var>()));
            resp->setProperty("total", index < total ? 1 : 0);
            return juce::var(resp);
        }
        const auto offset = static_cast<int>(std::clamp(static_cast<juce::int64>(obj.getProperty("offset", 0)),
                                                       juce::int64{0}, static_cast<juce::int64>(total)));
        resp->setProperty("params", buildParamArray(*slot.instance, paramIndex, offset));
        resp->setProperty("total", total);
        return juce::var(resp);
    });
}

juce::var PluginRack::handleSetParameter(const juce::var& obj) {
    const int slotIdxInt = static_cast<int>(obj.getProperty("slot_idx", -1));
    if (slotIdxInt < 0 || static_cast<uint32_t>(slotIdxInt) >= slotLimit()) {
        return makeErrorResponse("slot_idx out of bounds");
    }
    const uint32_t slotIdx = static_cast<uint32_t>(slotIdxInt);
    const int paramIdx = static_cast<int>(obj.getProperty("param_index", -1));
    const float value = std::clamp(
        static_cast<float>(static_cast<double>(obj.getProperty("normalized_value", 0.0))),
        0.0f,
        1.0f);

    return runOnMessageThreadSync([&]() -> juce::var {
        auto& slot = slots[slotIdx];
        if (slot.instance == nullptr) {
            return makeErrorResponse("slot has no loaded plugin");
        }
        const auto& params = slot.instance->getParameters();
        if (paramIdx < 0 || paramIdx >= params.size()) {
            return makeErrorResponse("param_index out of bounds");
        }
        params.getUnchecked(paramIdx)->setValueNotifyingHost(value);
        const uint32_t latency = static_cast<uint32_t>(std::max(0, slot.instance->getLatencySamples()));
        if (auto* shmSlot = shmSlotAt(slotIdx)) {
            shmSlot->reported_latency_samples.store(latency, std::memory_order_release);
        }
        return makeOkResponse();
    });
}

juce::var PluginRack::handleOpenEditor(const juce::var& obj) {
    const int slotIdxInt = static_cast<int>(obj.getProperty("slot_idx", -1));
    if (slotIdxInt < 0 || static_cast<uint32_t>(slotIdxInt) >= slotLimit()) {
        return makeErrorResponse("slot_idx out of bounds");
    }
    const uint32_t slotIdx = static_cast<uint32_t>(slotIdxInt);
    const juce::String title = obj.getProperty("title", "VST3 Editor").toString();

    return runOnMessageThreadSync([&]() -> juce::var {
        auto& slot = slots[slotIdx];
        if (slot.instance == nullptr) {
            return makeErrorResponse("slot has no loaded plugin");
        }

        if (slot.editorWindow != nullptr) {
            slot.editorWindow->setName(title);
            slot.editorWindow->setVisible(true);
            slot.editorWindow->toFront(true);
            return makeOkResponse();
        }

        if (!slot.instance->hasEditor()) {
            return makeErrorResponse("plugin does not provide a native GUI editor");
        }

        auto* editor = slot.instance->createEditorIfNeeded();
        if (editor == nullptr) {
            return makeErrorResponse("failed to create plugin editor");
        }

        auto win = std::make_unique<EditorHostWindow>(title, [this, slotIdx]() {
            auto& s = slots[slotIdx];
            if (s.editorWindow != nullptr) {
                s.editorWindow->setVisible(false);
                s.editorWindow->clearContentComponent();
                s.editorWindow.reset();
            }
        });
        win->setContentOwned(editor, true);
        win->setResizable(editor->isResizable(), false);
        win->centreWithSize(std::max(240, editor->getWidth()), std::max(160, editor->getHeight()));
        win->setVisible(true);
        win->toFront(true);
        slot.editorWindow = std::move(win);
        return makeOkResponse();
    });
}

juce::var PluginRack::handleCloseEditor(const juce::var& obj) {
    const int slotIdxInt = static_cast<int>(obj.getProperty("slot_idx", -1));
    if (slotIdxInt < 0 || static_cast<uint32_t>(slotIdxInt) >= slotLimit()) {
        return makeErrorResponse("slot_idx out of bounds");
    }
    const uint32_t slotIdx = static_cast<uint32_t>(slotIdxInt);

    return runOnMessageThreadSync([&]() -> juce::var {
        auto& slot = slots[slotIdx];
        if (slot.editorWindow != nullptr) {
            slot.editorWindow->setVisible(false);
            slot.editorWindow->clearContentComponent();
            slot.editorWindow.reset();
        }
        return makeOkResponse();
    });
}

juce::var PluginRack::handleResetPlugin(const juce::var& obj) {
    const int slotIdxInt = static_cast<int>(obj.getProperty("slot_idx", -1));
    if (slotIdxInt < 0 || static_cast<uint32_t>(slotIdxInt) >= slotLimit()) {
        return makeErrorResponse("slot_idx out of bounds");
    }
    const uint32_t slotIdx = static_cast<uint32_t>(slotIdxInt);

    return runOnMessageThreadSync([&]() -> juce::var {
        auto& slot = slots[slotIdx];
        if (slot.instance == nullptr) {
            return makeOkResponse();
        }

        if (auto* shmSlot = shmSlotAt(slotIdx)) {
            shmSlot->slot_state.store(
                humhum_ipc::SLOT_STATE_UNLOADING, std::memory_order_seq_cst);
            while (slot.inFlight.load(std::memory_order_acquire)) {
                _mm_pause();
            }
        }

        slot.instance->reset();
        slot.midiBuf.clear();
        for (int ch = 1; ch <= 16; ++ch) {
            slot.midiBuf.addEvent(juce::MidiMessage::allNotesOff(ch), 0);
            slot.midiBuf.addEvent(juce::MidiMessage::allSoundOff(ch), 0);
        }
        slot.audioBuf.clear();
        const int numCh = slot.audioBuf.getNumChannels();
        juce::AudioBuffer<float> blockView(slot.channelPtrs.data(), numCh, currentMaxBlockSize);
        try {
            slot.instance->processBlock(blockView, slot.midiBuf);
        } catch (...) {
        }
        slot.instance->reset();

        if (auto* shmSlot = shmSlotAt(slotIdx)) {
            shmSlot->slot_state.store(
                humhum_ipc::SLOT_STATE_READY, std::memory_order_release);
        }
        return makeOkResponse();
    });
}

void PluginRack::audioThreadLoop() {
    DWORD taskIndex = 0;
    const auto audioTask = AvSetMmThreadCharacteristicsW(L"Pro Audio", &taskIndex);
    if (audioTask != nullptr) {
        AvSetMmThreadPriority(audioTask, AVRT_PRIORITY_HIGH);
    } else {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    juce::ScopedNoDenormals noDenormals;

    while (!audioStopFlag.load(std::memory_order_acquire)) {
        if (shmHeader == nullptr || shmSlots == nullptr) {
            break;
        }
        if (shmHeader->shutdown_flag.load(std::memory_order_acquire) != 0) {
            break;
        }

        int32_t cmdSlot = -1;
        for (int spin = 0; spin < 4000; ++spin) {
            cmdSlot = shmHeader->active_slot_cmd.load(std::memory_order_acquire);
            if (cmdSlot >= 0) {
                break;
            }
            if (audioStopFlag.load(std::memory_order_relaxed) ||
                shmHeader->shutdown_flag.load(std::memory_order_relaxed) != 0) {
                break;
            }
            _mm_pause();
        }

        if (cmdSlot < 0) {
            if (audioStopFlag.load(std::memory_order_acquire) ||
                shmHeader->shutdown_flag.load(std::memory_order_acquire) != 0) {
                break;
            }
            shmHeader->worker_waiting.store(1, std::memory_order_seq_cst);
            cmdSlot = shmHeader->active_slot_cmd.load(std::memory_order_seq_cst);
            if (cmdSlot < 0) {
                WaitForSingleObject(reqEvent, 25);
                shmHeader->worker_waiting.store(0, std::memory_order_release);
                shmHeader->heartbeat_seq.fetch_add(1, std::memory_order_relaxed);
                continue;
            }
            shmHeader->worker_waiting.store(0, std::memory_order_release);
        }

        shmHeader->active_slot_cmd.store(-1, std::memory_order_release);

        if (cmdSlot >= 0 && static_cast<uint32_t>(cmdSlot) < shmMaxSlots) {
            const size_t sIdx = static_cast<size_t>(cmdSlot);
            auto& shmSlot = shmSlots[sIdx];
            const uint64_t reqSeq = shmSlot.req_seq.load(std::memory_order_acquire);
            if (shmSlot.resp_seq.load(std::memory_order_relaxed) != reqSeq) {
                processShmSlot(sIdx, shmSlot);
                shmSlot.resp_seq.store(reqSeq, std::memory_order_release);
                std::atomic_thread_fence(std::memory_order_seq_cst);
                if (shmHeader->host_waiting.load(std::memory_order_seq_cst) != 0 &&
                    respEvent != nullptr) {
                    SetEvent(respEvent);
                }
                shmHeader->total_processed_blocks.fetch_add(1, std::memory_order_relaxed);
            }
        }
    }
    if (audioTask != nullptr) {
        AvRevertMmThreadCharacteristics(audioTask);
    }
}

void PluginRack::processShmSlot(size_t slotIdx, humhum_ipc::ShmPluginSlot& shmSlot) {
    const uint32_t frames = std::min(
        shmSlot.num_frames,
        static_cast<uint32_t>(std::min(currentMaxBlockSize, static_cast<int>(humhum_ipc::SHM_MAX_BLOCK_SIZE))));
    if (frames == 0) {
        return;
    }

    auto& runtime = slots[slotIdx];
    runtime.inFlight.store(true, std::memory_order_seq_cst);

    if (shmSlot.slot_state.load(std::memory_order_seq_cst) != humhum_ipc::SLOT_STATE_READY ||
        runtime.instance == nullptr) {
        std::fill_n(shmSlot.out_l, frames, 0.0f);
        std::fill_n(shmSlot.out_r, frames, 0.0f);
        runtime.inFlight.store(false, std::memory_order_release);
        return;
    }

    const auto t0 = std::chrono::steady_clock::now();

    const bool wantOffline = (shmSlot.flags & humhum_ipc::FLAG_OFFLINE) != 0;
    if (wantOffline != runtime.currentOffline) {
        runtime.instance->setNonRealtime(wantOffline);
        runtime.currentOffline = wantOffline;
    }

    if ((shmSlot.flags & humhum_ipc::FLAG_FLUSH_TAIL) != 0) {
        runtime.instance->reset();
    }

    if (runtime.playHead != nullptr) {
        const bool isPlaying = (shmSlot.flags & humhum_ipc::FLAG_PLAYING) != 0;
        runtime.playHead->update(
            shmSlot.bpm, shmSlot.playhead_sample, shmSlot.playhead_beat, isPlaying, currentSampleRate);
    }

    runtime.midiBuf.clear();
    const uint32_t midiCount = std::min(
        shmSlot.midi_event_count, static_cast<uint32_t>(humhum_ipc::SHM_MAX_MIDI_EVENTS));
    for (uint32_t i = 0; i < midiCount; ++i) {
        const auto& ev = shmSlot.midi_events[i];
        const int sampleOff = static_cast<int>(std::min(ev.sample_offset, frames - 1));
        if (midiEventLength(ev.status) == 2) {
            runtime.midiBuf.addEvent(juce::MidiMessage(ev.status, ev.data1), sampleOff);
        } else {
            runtime.midiBuf.addEvent(juce::MidiMessage(ev.status, ev.data1, ev.data2), sampleOff);
        }
    }

    const int numCh = runtime.audioBuf.getNumChannels();
    // Inputs and plugin outputs are written through cached pointers, outside JUCE clear tracking.
    runtime.audioBuf.setNotClear();
    runtime.audioBuf.clear(0, static_cast<int>(frames));
    bool validBuses = true;
    for (size_t b = 0; b < runtime.inputs.size(); ++b) {
        if (b != 0 && (shmSlot.input_bus_mask & (1u << b)) == 0) continue;
        const auto [first, count] = runtime.inputs[b];
        if (count == 0 || first < 0 || first + count > numCh) { if (b != 0) validBuses = false; continue; }
        const auto* l = b == 0 ? shmSlot.in_l : shmSlot.aux_inputs[b - 1].left;
        const auto* r = b == 0 ? shmSlot.in_r : shmSlot.aux_inputs[b - 1].right;
        if (count == 1) {
            for (uint32_t i = 0; i < frames; ++i) runtime.channelPtrs[static_cast<size_t>(first)][i] = 0.5f * (l[i] + r[i]);
        } else {
            std::copy_n(l, frames, runtime.channelPtrs[static_cast<size_t>(first)]);
            std::copy_n(r, frames, runtime.channelPtrs[static_cast<size_t>(first + 1)]);
        }
    }

    bool ok = true;
    try {
        auto& blockView = runtime.blockViews[static_cast<size_t>(frames - 1)];
        blockView.setNotClear();
        const auto count = shmSlot.parameter_count;
        if (count == 0) {
            runtime.instance->processBlock(blockView, runtime.midiBuf);
        } else if (count > humhum_ipc::SHM_MAX_PARAM_EVENTS) {
            ok = false;
        } else {
            std::array<Vst3AutomationBlock::Point, humhum_ipc::SHM_MAX_PARAM_EVENTS> points;
            for (uint32_t i = 0; i < count; ++i) {
                const auto& event = shmSlot.parameters[i];
                if (event.sample_offset >= frames || !std::isfinite(event.value)
                    || event.value < 0.0f || event.value > 1.0f || (i != 0 && points[i - 1].parameterId > event.param_id)) {
                    ok = false;
                    break;
                }
                points[i] = { event.param_id, static_cast<int>(event.sample_offset), event.value };
            }
            if (ok) {
                Vst3AutomationBlock automation(blockView, runtime.midiBuf, points.data(), count);
                runtime.instance->getExtensions(automation);
                ok = automation.processed;
            }
        }
    } catch (...) {
        ok = false;
    }

    for (size_t b = 1; b < runtime.outputs.size(); ++b) {
        if ((shmSlot.output_bus_mask & (1u << b)) != 0 && runtime.outputs[b].count == 0) validBuses = false;
    }
    if (!ok || !validBuses) {
        std::fill_n(shmSlot.out_l, frames, 0.0f);
        std::fill_n(shmSlot.out_r, frames, 0.0f);
        shmSlot.slot_state.store(humhum_ipc::SLOT_STATE_FAULTED, std::memory_order_release);
    } else {
        for (size_t b = 0; b < runtime.outputs.size(); ++b) {
            if (b != 0 && (shmSlot.output_bus_mask & (1u << b)) == 0) continue;
            const auto [first, count] = runtime.outputs[b];
            const float* srcL = count > 0 && first >= 0 && first < numCh ? runtime.channelPtrs[static_cast<size_t>(first)] : nullptr;
            const float* srcR = count == 2 && first + 1 < numCh ? runtime.channelPtrs[static_cast<size_t>(first + 1)] : srcL;
            auto* l = b == 0 ? shmSlot.out_l : shmSlot.aux_outputs[b - 1].left;
            auto* r = b == 0 ? shmSlot.out_r : shmSlot.aux_outputs[b - 1].right;
            for (uint32_t i = 0; i < frames; ++i) {
                l[i] = srcL != nullptr ? sanitizeFloat(srcL[i]) : 0.0f;
                r[i] = srcR != nullptr ? sanitizeFloat(srcR[i]) : 0.0f;
            }
        }
        const uint32_t lat = static_cast<uint32_t>(std::max(0, runtime.instance->getLatencySamples()));
        shmSlot.reported_latency_samples.store(lat, std::memory_order_release);
    }

    const auto elapsedUs = std::chrono::duration_cast<std::chrono::microseconds>(
        std::chrono::steady_clock::now() - t0).count();
    shmSlot.last_process_us.store(static_cast<uint32_t>(std::max<int64_t>(0, elapsedUs)), std::memory_order_relaxed);
    runtime.inFlight.store(false, std::memory_order_release);
}

void PluginRack::stopAudioThreadAndCloseShm() {
    audioStopFlag.store(true, std::memory_order_release);
    if (shmHeader != nullptr) {
        shmHeader->shutdown_flag.store(1, std::memory_order_release);
    }
    if (reqEvent != nullptr) {
        SetEvent(reqEvent);
    }
    if (audioThread.joinable()) {
        audioThread.join();
    }
    if (reqEvent != nullptr) {
        CloseHandle(reqEvent);
        reqEvent = nullptr;
    }
    if (respEvent != nullptr) {
        CloseHandle(respEvent);
        respEvent = nullptr;
    }
    if (shmBaseView != nullptr) {
        UnmapViewOfFile(shmBaseView);
        shmBaseView = nullptr;
    }
    shmHeader = nullptr;
    shmSlots = nullptr;
    shmMaxSlots = 0;
    if (shmHandle != nullptr) {
        CloseHandle(shmHandle);
        shmHandle = nullptr;
    }
}

void PluginRack::shutdownAll() {
    if (shuttingDown.exchange(true, std::memory_order_acq_rel)) {
        return;
    }
    stopAudioThreadAndCloseShm();
    runOnMessageThreadSync([&]() {
        for (uint32_t i = 0; i < static_cast<uint32_t>(humhum_ipc::MAX_VST3_SLOTS); ++i) {
            unloadSlotInternal(i);
        }
        return true;
    });
}

} // namespace humhum_worker
