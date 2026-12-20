// SPDX-License-Identifier: GPL-3.0-only
#include <windows.h>
#include <objbase.h>
#include <iasiodrv.h>
#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <cwchar>
#include <iostream>
#include <memory>
#include <string>
#include <vector>

namespace {
constexpr std::uint32_t magic = 0x48415349;
constexpr std::uint32_t version = 2;
constexpr long maxChannels = 16;
constexpr std::uint32_t capacity = 16384;
constexpr std::uint32_t maxFrames = 4096;
enum Status : std::uint32_t { waiting = 0, ready = 1, failed = 2 };
using Frame = std::array<float, maxChannels>;
struct alignas(64) Ring {
    std::atomic<std::uint32_t> read;
    std::atomic<std::uint32_t> write;
    Frame samples[capacity];
    std::array<std::byte, 56> padding;
};
struct alignas(64) Shared {
    std::uint32_t magic;
    std::uint32_t version;
    std::atomic<std::uint32_t> stop;
    std::atomic<std::uint32_t> status;
    std::atomic<std::uint32_t> bufferFrames;
    std::atomic<std::uint32_t> inputChannels;
    std::atomic<std::uint32_t> outputChannels;
    std::atomic<std::uint32_t> capture;
    std::atomic<std::uint32_t> xruns;
    std::atomic<std::uint32_t> overruns;
    char error[256];
    std::array<std::byte, 24> padding;
    Ring output;
    Ring input;
};
static_assert(std::atomic<std::uint32_t>::is_always_lock_free);
static_assert(sizeof(Ring) == 1048640 && sizeof(Shared) == 2097600);
static_assert(offsetof(Shared, output) == 320 && offsetof(Shared, input) == 1048960);

struct Driver {
    std::wstring name;
    std::wstring id;
};

std::vector<Driver> drivers() {
    std::vector<Driver> result;
    for (const auto hive : {HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER}) {
        HKEY key{};
        if (RegOpenKeyExW(hive, L"SOFTWARE\\ASIO", 0, KEY_READ, &key) != ERROR_SUCCESS) continue;
        for (DWORD index = 0;; ++index) {
            wchar_t name[256]{};
            auto len = static_cast<DWORD>(std::size(name));
            const auto code = RegEnumKeyExW(key, index, name, &len, nullptr, nullptr, nullptr, nullptr);
            if (code == ERROR_NO_MORE_ITEMS) break;
            if (code != ERROR_SUCCESS) continue;
            wchar_t id[42]{};
            auto bytes = static_cast<DWORD>(sizeof(id));
            GUID guid{};
            if (RegGetValueW(key, name, L"CLSID", RRF_RT_REG_SZ, nullptr, id, &bytes) != ERROR_SUCCESS
                || FAILED(CLSIDFromString(id, &guid))) continue;
            if (std::ranges::none_of(result, [&](const auto& item) { return _wcsicmp(item.id.c_str(), id) == 0; })) {
                result.push_back({name, id});
            }
        }
        RegCloseKey(key);
    }
    return result;
}

std::string utf8(const std::wstring& text) {
    const auto length = static_cast<int>(text.size());
    const auto bytes = WideCharToMultiByte(CP_UTF8, 0, text.data(), length, nullptr, 0, nullptr, nullptr);
    std::string result(static_cast<std::size_t>(bytes), '\0');
    WideCharToMultiByte(CP_UTF8, 0, text.data(), length, result.data(), bytes, nullptr, nullptr);
    std::ranges::replace(result, '\t', ' ');
    std::ranges::replace(result, '\r', ' ');
    std::ranges::replace(result, '\n', ' ');
    return result;
}

struct Map {
    HANDLE handle{};
    Shared* state{};
    explicit Map(const wchar_t* name) {
        handle = OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, name);
        if (handle) state = static_cast<Shared*>(MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(Shared)));
    }
    ~Map() {
        if (state) UnmapViewOfFile(state);
        if (handle) CloseHandle(handle);
    }
};

enum class Encoding { integer, real };
struct Format {
    Encoding mode;
    bool little;
    unsigned bytes;
    unsigned bits;
};

Format sampleFormat(ASIOSampleType type) noexcept {
    switch (type) {
    case ASIOSTInt16MSB: return {Encoding::integer, false, 2, 16};
    case ASIOSTInt24MSB: return {Encoding::integer, false, 3, 24};
    case ASIOSTInt32MSB: return {Encoding::integer, false, 4, 32};
    case ASIOSTFloat32MSB: return {Encoding::real, false, 4, 32};
    case ASIOSTFloat64MSB: return {Encoding::real, false, 8, 64};
    case ASIOSTInt32MSB16: return {Encoding::integer, false, 4, 16};
    case ASIOSTInt32MSB18: return {Encoding::integer, false, 4, 18};
    case ASIOSTInt32MSB20: return {Encoding::integer, false, 4, 20};
    case ASIOSTInt32MSB24: return {Encoding::integer, false, 4, 24};
    case ASIOSTInt16LSB: return {Encoding::integer, true, 2, 16};
    case ASIOSTInt24LSB: return {Encoding::integer, true, 3, 24};
    case ASIOSTInt32LSB: return {Encoding::integer, true, 4, 32};
    case ASIOSTFloat32LSB: return {Encoding::real, true, 4, 32};
    case ASIOSTFloat64LSB: return {Encoding::real, true, 8, 64};
    case ASIOSTInt32LSB16: return {Encoding::integer, true, 4, 16};
    case ASIOSTInt32LSB18: return {Encoding::integer, true, 4, 18};
    case ASIOSTInt32LSB20: return {Encoding::integer, true, 4, 20};
    case ASIOSTInt32LSB24: return {Encoding::integer, true, 4, 24};
    default: return {Encoding::integer, true, 0, 0};
    }
}

std::uint64_t readBits(Format format, const unsigned char* buffer) noexcept {
    std::uint64_t result = 0;
    for (unsigned i = 0; i < format.bytes; ++i) {
        result |= std::uint64_t{buffer[format.little ? i : format.bytes - 1 - i]} << (i * 8);
    }
    return result;
}

float readSample(Format format, const unsigned char* buffer) noexcept {
    const auto raw = readBits(format, buffer);
    float value{};
    if (format.mode == Encoding::real && format.bytes == 4) {
        const auto narrow = static_cast<std::uint32_t>(raw);
        std::memcpy(&value, &narrow, sizeof(value));
    } else if (format.mode == Encoding::real) {
        double sample;
        std::memcpy(&sample, &raw, sizeof(sample));
        value = static_cast<float>(sample);
    } else {
        const auto sign = std::uint64_t{1} << (format.bits - 1);
        const auto masked = raw & (sign * 2 - 1);
        const auto signedValue = static_cast<std::int64_t>(masked ^ sign) - static_cast<std::int64_t>(sign);
        value = static_cast<float>(static_cast<double>(signedValue) / static_cast<double>(sign));
    }
    return std::isfinite(value) ? std::clamp(value, -1.0f, 1.0f) : 0.0f;
}

void writeSample(Format format, unsigned char* buffer, float value) noexcept {
    value = std::isfinite(value) ? std::clamp(value, -1.0f, 1.0f) : 0.0f;
    std::uint64_t raw{};
    if (format.mode == Encoding::real && format.bytes == 4) {
        std::uint32_t bits;
        std::memcpy(&bits, &value, sizeof(bits));
        raw = bits;
    } else if (format.mode == Encoding::real) {
        const auto sample = static_cast<double>(value);
        std::memcpy(&raw, &sample, sizeof(raw));
    } else {
        const auto sign = std::int64_t{1} << (format.bits - 1);
        const auto sample = static_cast<std::int64_t>(static_cast<double>(value) * static_cast<double>(sign));
        raw = static_cast<std::uint64_t>(std::clamp(sample, -sign, sign - 1));
    }
    for (unsigned i = 0; i < format.bytes; ++i) {
        buffer[format.little ? i : format.bytes - 1 - i] = static_cast<unsigned char>(raw >> (i * 8));
    }
}

struct Stream {
    Shared& shared;
    IASIO& driver;
    long frames{};
    long inputs{};
    long outputs{};
    double rate{};
    bool opened{};
    bool running{};
    bool useOutputReady{};
    std::atomic<bool> reset{};
    std::array<ASIOBufferInfo, maxChannels * 2> buffers{};
    std::array<Format, maxChannels * 2> formats{};

    ~Stream() {
        if (running) driver.stop();
        if (opened) driver.disposeBuffers();
    }

    void process(long slot) noexcept {
        if (slot < 0 || slot >= 2) return;
        auto& out = shared.output;
        auto& in = shared.input;
        auto outputRead = out.read.load(std::memory_order_relaxed);
        const auto outputAvailable = std::min(out.write.load(std::memory_order_acquire) - outputRead, static_cast<std::uint32_t>(frames));
        if (outputAvailable < static_cast<std::uint32_t>(frames)) shared.xruns.fetch_add(1, std::memory_order_relaxed);
        auto inputWrite = in.write.load(std::memory_order_relaxed);
        const auto gather = inputs > 0 && shared.capture.load(std::memory_order_acquire) != 0;
        const auto inputAvailable = gather ? capacity - (inputWrite - in.read.load(std::memory_order_acquire)) : 0;
        if (gather && inputAvailable < static_cast<std::uint32_t>(frames)) shared.overruns.fetch_add(1, std::memory_order_relaxed);
        for (std::uint32_t sample = 0; sample < static_cast<std::uint32_t>(frames); ++sample) {
            Frame playback{};
            if (sample < outputAvailable) playback = out.samples[(outputRead++) & (capacity - 1)];
            for (long channel = 0; channel < outputs; ++channel) {
                const auto index = inputs + channel;
                const auto format = formats[index];
                auto* destination = static_cast<unsigned char*>(buffers[index].buffers[slot]);
                const auto value = playback[channel];
                writeSample(format, destination + sample * format.bytes, value);
            }
            if (sample < inputAvailable) {
                Frame captured{};
                for (long channel = 0; channel < inputs; ++channel) {
                    const auto format = formats[channel];
                    const auto* source = static_cast<const unsigned char*>(buffers[channel].buffers[slot]);
                    captured[channel] = readSample(format, source + sample * format.bytes);
                }
                in.samples[(inputWrite++) & (capacity - 1)] = captured;
            }
        }
        out.read.store(outputRead, std::memory_order_release);
        if (gather) in.write.store(inputWrite, std::memory_order_release);
        if (useOutputReady) driver.outputReady();
    }
};

std::atomic<Stream*> audioStream{};
void bufferSwitch(long slot, ASIOBool) {
    if (auto* stream = audioStream.load(std::memory_order_acquire)) stream->process(slot);
}
ASIOTime* timeInfo(ASIOTime*, long slot, ASIOBool direct) {
    bufferSwitch(slot, direct);
    return nullptr;
}
void rateChanged(ASIOSampleRate rate) {
    if (auto* stream = audioStream.load(std::memory_order_acquire); stream && rate != stream->rate) {
        stream->reset.store(true, std::memory_order_release);
    }
}
long driverMessage(long selector, long value, void*, double*) {
    switch (selector) {
    case kAsioSelectorSupported:
        return value == kAsioEngineVersion || value == kAsioResetRequest
            || value == kAsioSupportsTimeInfo || value == kAsioResyncRequest;
    case kAsioEngineVersion: return 2;
    case kAsioSupportsTimeInfo: return 1;
    case kAsioResetRequest:
    case kAsioResyncRequest:
        if (auto* stream = audioStream.load(std::memory_order_acquire)) stream->reset.store(true, std::memory_order_release);
        return 1;
    default: return 0;
    }
}

int fail(Shared& shared, const char* reason) {
    strncpy_s(shared.error, reason, _TRUNCATE);
    shared.status.store(failed, std::memory_order_release);
    return 1;
}

bool acceptsBuffer(long frames, long minimum, long maximum, long granularity) {
    if (frames < minimum || frames > maximum || frames <= 0 || frames > maxFrames) return false;
    if (granularity == -1) return (frames & (frames - 1)) == 0;
    if (granularity == 0) return frames == minimum || frames == maximum;
    return (frames - minimum) % granularity == 0;
}

int run(Shared& shared, const wchar_t* selected, double rate, long requested, HANDLE parent) {
    const auto found = drivers();
    const auto chosen = *selected == L'\0' ? found.begin()
        : std::ranges::find_if(found, [&](const auto& item) { return _wcsicmp(item.id.c_str(), selected) == 0; });
    if (chosen == found.end()) return fail(shared, "No matching ASIO driver is installed.");
    GUID id{};
    CLSIDFromString(chosen->id.c_str(), &id);
    IASIO* instance{};
    if (FAILED(CoCreateInstance(id, nullptr, CLSCTX_INPROC_SERVER, id, reinterpret_cast<void**>(&instance))) || !instance) {
        return fail(shared, "Cannot open the selected 64-bit ASIO driver.");
    }
    const auto driver = std::unique_ptr<IASIO, void(*)(IASIO*)>(instance, [](IASIO* value) { value->Release(); });
    if (!driver->init(GetDesktopWindow())) return fail(shared, "The ASIO driver rejected initialization.");
    Stream stream{shared, *driver};
    if (driver->getChannels(&stream.inputs, &stream.outputs) != ASE_OK || stream.outputs < 1) {
        return fail(shared, "The ASIO driver exposes no output channels.");
    }
    stream.inputs = std::clamp(stream.inputs, 0L, maxChannels);
    stream.outputs = std::clamp(stream.outputs, 1L, maxChannels);
    stream.rate = rate;
    ASIOSampleRate current{};
    if (driver->getSampleRate(&current) != ASE_OK || (current != rate && driver->setSampleRate(rate) != ASE_OK)) {
        return fail(shared, "The ASIO driver does not support the selected sample rate.");
    }
    long minimum{}, maximum{}, preferred{}, granularity{};
    if (driver->getBufferSize(&minimum, &maximum, &preferred, &granularity) != ASE_OK) {
        return fail(shared, "Cannot query the ASIO driver's supported buffer size.");
    }
    stream.frames = requested ? requested : preferred;
    if (stream.frames != preferred && !acceptsBuffer(stream.frames, minimum, maximum, granularity)) {
        return fail(shared, "The ASIO driver does not support the selected buffer size.");
    }
    if (stream.frames <= 0 || stream.frames > maxFrames) return fail(shared, "ASIO buffer size is out of range.");
    for (long i = 0; i < stream.inputs + stream.outputs; ++i) {
        auto& buffer = stream.buffers[i];
        buffer.isInput = i < stream.inputs;
        buffer.channelNum = buffer.isInput ? i : i - stream.inputs;
        ASIOChannelInfo channel{};
        channel.channel = buffer.channelNum;
        channel.isInput = buffer.isInput;
        if (driver->getChannelInfo(&channel) != ASE_OK || (stream.formats[i] = sampleFormat(channel.type)).bytes == 0) {
            return fail(shared, "The ASIO channel sample format is unsupported.");
        }
    }
    ASIOCallbacks callbacks{bufferSwitch, rateChanged, driverMessage, timeInfo};
    if (driver->createBuffers(stream.buffers.data(), stream.inputs + stream.outputs, stream.frames, &callbacks) != ASE_OK) {
        return fail(shared, "Cannot allocate buffers on the ASIO driver.");
    }
    stream.opened = true;
    stream.useOutputReady = driver->outputReady() == ASE_OK;
    audioStream.store(&stream, std::memory_order_release);
    if (driver->start() != ASE_OK) {
        audioStream.store(nullptr, std::memory_order_release);
        return fail(shared, "The ASIO driver did not start streaming.");
    }
    stream.running = true;
    shared.bufferFrames.store(static_cast<std::uint32_t>(stream.frames), std::memory_order_release);
    shared.outputChannels.store(static_cast<std::uint32_t>(stream.outputs), std::memory_order_release);
    shared.inputChannels.store(static_cast<std::uint32_t>(stream.inputs), std::memory_order_release);
    shared.status.store(ready, std::memory_order_release);
    while (!shared.stop.load(std::memory_order_acquire) && !stream.reset.load(std::memory_order_acquire)) {
        MSG message{};
        while (PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if (WaitForSingleObject(parent, 5) == WAIT_OBJECT_0) break;
    }
    driver->stop();
    stream.running = false;
    audioStream.store(nullptr, std::memory_order_release);
    if (stream.reset.load(std::memory_order_acquire)) return fail(shared, "The ASIO driver changed; reopen audio preferences.");
    return 0;
}

int selfTest() {
    for (auto type : {ASIOSTInt16LSB, ASIOSTInt24MSB, ASIOSTInt32LSB24, ASIOSTFloat32LSB, ASIOSTFloat64MSB}) {
        auto format = sampleFormat(type);
        std::array<unsigned char, 8> bytes{};
        writeSample(format, bytes.data(), -0.375f);
        if (std::abs(readSample(format, bytes.data()) + 0.375f) > 0.0001f) return 1;
    }
    std::cout << "ASIO IPC layout and sample conversion verified\n";
    return 0;
}
} // namespace

int wmain(int argc, wchar_t** argv) {
    if (argc == 2 && std::wcscmp(argv[1], L"--list") == 0) {
        for (const auto& driver : drivers()) std::cout << utf8(driver.id) << '\t' << utf8(driver.name) << '\n';
        return 0;
    }
    if (argc == 2 && std::wcscmp(argv[1], L"--self-test") == 0) return selfTest();
    if (argc != 7 || std::wcscmp(argv[1], L"--stream") != 0) return 2;
    const Map map{argv[2]};
    if (!map.state || map.state->magic != magic || map.state->version != version) return 3;
    const auto parent = OpenProcess(SYNCHRONIZE, FALSE, std::wcstoul(argv[6], nullptr, 10));
    if (!parent) return fail(*map.state, "The parent audio process is no longer available.");
    if (FAILED(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED))) return fail(*map.state, "Cannot initialize the ASIO COM apartment.");
    const auto result = run(*map.state, argv[3], std::wcstod(argv[4], nullptr), std::wcstol(argv[5], nullptr, 10), parent);
    CoUninitialize();
    CloseHandle(parent);
    return result;
}
