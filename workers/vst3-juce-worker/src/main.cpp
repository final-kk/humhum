#include "plugin_rack.hpp"
#include "scoped_file_view.hpp"

#include <atomic>
#include <string>
#include <thread>

namespace {

std::wstring utf8ToWide(const juce::String& s) {
    return std::wstring(s.toWideCharPointer());
}

bool writeAllPipe(HANDLE pipe, const std::string& data) {
    size_t offset = 0;
    while (offset < data.size()) {
        DWORD written = 0;
        const DWORD chunk = static_cast<DWORD>(data.size() - offset);
        if (!WriteFile(pipe, data.data() + offset, chunk, &written, nullptr)) {
            return false;
        }
        if (written == 0) {
            return false;
        }
        offset += written;
    }
    return true;
}

class Vst3WorkerApplication final : public juce::JUCEApplication {
public:
    const juce::String getApplicationName() override { return "humhum-vst3-worker"; }
    const juce::String getApplicationVersion() override { return "0.1.0"; }
    bool moreThanOneInstanceAllowed() override { return true; }

    void initialise(const juce::String& commandLine) override {
        const auto args = juce::StringArray::fromTokens(commandLine, true);
        juce::String pipeName;
        juce::String viewFrom;
        juce::String viewTo;
        juce::String editorFile;
        scanOnly = args.contains("--scan-only");
        for (int i = 0; i + 1 < args.size(); ++i) {
            if (args[i] == "--pipe") {
                pipeName = args[++i].unquoted();
            } else if (args[i] == "--file-view-from") {
                viewFrom = args[++i].unquoted();
            } else if (args[i] == "--file-view-to") {
                viewTo = args[++i].unquoted();
            } else if (args[i] == "--editor-file") {
                editorFile = args[++i].unquoted();
            }
        }
        if (editorFile.isNotEmpty() && (!juce::File::isAbsolutePath(editorFile)
            || viewFrom.isNotEmpty() || viewTo.isNotEmpty())) {
            setApplicationReturnValue(4);
            quit();
            return;
        }
        if ((viewFrom.isNotEmpty() || viewTo.isNotEmpty())
            && !humhum_worker::installScopedFileView(utf8ToWide(viewFrom), utf8ToWide(viewTo))) {
            setApplicationReturnValue(4);
            quit();
            return;
        }

        if (pipeName.isEmpty()) {
            setApplicationReturnValue(2);
            quit();
            return;
        }

        const auto widePipe = utf8ToWide(pipeName);
        for (int attempt = 0; attempt < 50; ++attempt) {
            pipeHandle = CreateFileW(
                widePipe.c_str(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                nullptr,
                OPEN_EXISTING,
                0,
                nullptr);
            if (pipeHandle != INVALID_HANDLE_VALUE) {
                break;
            }
            if (GetLastError() == ERROR_PIPE_BUSY) {
                WaitNamedPipeW(widePipe.c_str(), 100);
            } else {
                Sleep(25);
            }
        }

        if (pipeHandle == INVALID_HANDLE_VALUE) {
            setApplicationReturnValue(3);
            quit();
            return;
        }

        rack = std::make_unique<humhum_worker::PluginRack>(
            editorFile.isEmpty() ? juce::File{} : juce::File(editorFile));
        controlStop.store(false, std::memory_order_release);
        controlThread = std::thread([this]() { runControlLoop(); });
    }

    void shutdown() override {
        controlStop.store(true, std::memory_order_release);
        if (pipeHandle != INVALID_HANDLE_VALUE) {
            CancelIoEx(pipeHandle, nullptr);
            CloseHandle(pipeHandle);
            pipeHandle = INVALID_HANDLE_VALUE;
        }
        if (controlThread.joinable()) {
            controlThread.join();
        }
        if (rack != nullptr) {
            rack->shutdownAll();
            rack.reset();
        }
    }

    void systemRequestedQuit() override {
        quit();
    }

private:
    void runControlLoop() {
        std::string buffer;
        buffer.reserve(8192);
        char temp[4096];

        while (!controlStop.load(std::memory_order_acquire)) {
            const auto nlPos = buffer.find('\n');
            if (nlPos != std::string::npos) {
                std::string line = buffer.substr(0, nlPos);
                buffer.erase(0, nlPos + 1);
                if (!line.empty() && line.back() == '\r') {
                    line.pop_back();
                }
                if (line.empty()) {
                    continue;
                }

                bool shouldShutdown = false;
                const juce::String req = juce::String::fromUTF8(line.data(), static_cast<int>(line.size()));
                bool progressFailed = false;
                const auto sendProgress = [this, &progressFailed](const juce::String& progressLine) {
                    if (progressFailed) {
                        return;
                    }
                    std::string frame = progressLine.toStdString();
                    frame.push_back('\n');
                    if (!writeAllPipe(pipeHandle, frame)) {
                        progressFailed = true;
                    }
                };
                const juce::String resp = rack->handleControlJson(req, scanOnly, sendProgress, shouldShutdown);
                if (progressFailed) {
                    break;
                }

                std::string out = resp.toStdString();
                out.push_back('\n');
                if (!writeAllPipe(pipeHandle, out)) {
                    break;
                }

                if (shouldShutdown) {
                    juce::MessageManager::callAsync([this]() { quit(); });
                    break;
                }
                continue;
            }

            DWORD bytesRead = 0;
            if (!ReadFile(pipeHandle, temp, sizeof(temp), &bytesRead, nullptr) || bytesRead == 0) {
                juce::MessageManager::callAsync([this]() { quit(); });
                break;
            }
            buffer.append(temp, bytesRead);
        }
    }

    HANDLE pipeHandle = INVALID_HANDLE_VALUE;
    std::unique_ptr<humhum_worker::PluginRack> rack;
    std::thread controlThread;
    std::atomic<bool> controlStop{false};
    bool scanOnly = false;
};

} // namespace

START_JUCE_APPLICATION(Vst3WorkerApplication)
