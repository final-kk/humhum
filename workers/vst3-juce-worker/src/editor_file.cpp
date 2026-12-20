#include "editor_file.hpp"

#include <windows.h>
#include <ole2.h>
#include <shlobj.h>
#include <MinHook.h>

#include <pluginterfaces/gui/iplugview.h>
#include <pluginterfaces/vst/ivsteditcontroller.h>

namespace humhum_worker {
namespace {

struct EditorController final : juce::ExtensionsVisitor {
    void visitVST3Client(const VST3Client& client) override {
        controller = client.getIEditControllerPtr();
    }

    Steinberg::Vst::IEditController* controller = nullptr;
};

struct FileTarget {
    HWND parent = nullptr;
    HWND window = nullptr;
    IDropTarget* target = nullptr;
};

using RegisterDropTarget = decltype(&RegisterDragDrop);
RegisterDropTarget originalRegister = nullptr;
thread_local FileTarget* pendingTarget = nullptr;

HRESULT WINAPI registerDropTarget(HWND window, IDropTarget* target) {
    const auto result = originalRegister(window, target);
    if (SUCCEEDED(result) && pendingTarget != nullptr && pendingTarget->target == nullptr
        && target != nullptr && (window == pendingTarget->parent || IsChild(pendingTarget->parent, window))) {
        target->AddRef();
        pendingTarget->window = window;
        pendingTarget->target = target;
    }
    return result;
}

juce::Result deliverToTarget(const FileTarget& receiver, const juce::File& file) {
    const auto absolutePath = file.getFullPathName();
    auto* item = ILCreateFromPathW(absolutePath.toWideCharPointer());
    auto* parent = item != nullptr ? ILCloneFull(item) : nullptr;
    const juce::ScopeGuard freeItems {[&] {
        CoTaskMemFree(item);
        CoTaskMemFree(parent);
    }};
    if (parent == nullptr || !ILRemoveLastID(parent))
        return juce::Result::fail("could not identify the editor task file");

    IDataObject* data = nullptr;
    PCUITEMID_CHILD child = ILFindLastID(item);
    if (FAILED(SHCreateDataObject(parent, 1, &child, nullptr, IID_PPV_ARGS(&data))))
        return juce::Result::fail("could not prepare the editor file data object");
    const juce::ScopeGuard releaseData {[&] { data->Release(); }};

    RECT bounds {};
    if (!GetClientRect(receiver.window, &bounds) || bounds.right <= 0 || bounds.bottom <= 0)
        return juce::Result::fail("the inactive plugin view has no usable bounds");
    POINT position { bounds.right * 3 / 4, bounds.bottom / 3 };
    if (!ClientToScreen(receiver.window, &position))
        return juce::Result::fail("could not locate the plugin view file target");

    const POINTL point { position.x, position.y };
    auto effect = static_cast<DWORD>(DROPEFFECT_COPY);
    if (FAILED(receiver.target->DragEnter(data, MK_LBUTTON, point, &effect))
        || effect == DROPEFFECT_NONE
        || FAILED(receiver.target->DragOver(MK_LBUTTON, point, &effect))) {
        receiver.target->DragLeave();
        return juce::Result::fail("the plugin view rejected the editor task file");
    }
    if (FAILED(receiver.target->Drop(data, 0, point, &effect)))
        return juce::Result::fail("the plugin view could not receive the editor task file");

    return juce::Result::ok();
}

} // namespace

juce::Result deliverEditorFile(juce::AudioPluginInstance& instance, const juce::File& file) {
    jassert(juce::MessageManager::getInstance()->isThisTheMessageThread());
    if (!file.existsAsFile())
        return juce::Result::fail("the editor task file is missing");

    EditorController visitor;
    instance.getExtensions(visitor);
    if (visitor.controller == nullptr)
        return juce::Result::fail("the plugin does not provide a VST3 edit controller");

    if (FAILED(OleInitialize(nullptr)))
        return juce::Result::fail("could not initialize OLE for the plugin view");
    const juce::ScopeGuard uninitializeOle {[] { OleUninitialize(); }};

    const auto window = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, L"Static", L"",
                                       WS_POPUP | WS_CLIPCHILDREN, -20000, -20000, 1024, 768,
                                       nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    if (window == nullptr)
        return juce::Result::fail("could not create the inactive plugin view host");
    const juce::ScopeGuard destroyWindow {[&] { DestroyWindow(window); }};

    const auto initialized = MH_Initialize();
    if (initialized != MH_OK && initialized != MH_ERROR_ALREADY_INITIALIZED)
        return juce::Result::fail("could not initialize the plugin view file target capture");
    void* hook = nullptr;
    if (MH_CreateHookApiEx(L"ole32.dll", "RegisterDragDrop", reinterpret_cast<void*>(registerDropTarget),
                           reinterpret_cast<void**>(&originalRegister), &hook) != MH_OK)
        return juce::Result::fail("could not capture the plugin view file target");
    const juce::ScopeGuard removeHook {[&] { MH_RemoveHook(hook); }};
    if (MH_EnableHook(hook) != MH_OK)
        return juce::Result::fail("could not enable plugin view file target capture");

    FileTarget receiver { window };
    const juce::ScopeGuard releaseTarget {[&] {
        pendingTarget = nullptr;
        if (receiver.target != nullptr)
            receiver.target->Release();
    }};
    pendingTarget = &receiver;
    auto* view = visitor.controller->createView(Steinberg::Vst::ViewType::kEditor);
    if (view == nullptr)
        return juce::Result::fail("the plugin does not provide a VST3 editor view");
    const juce::ScopeGuard releaseView {[&] { view->release(); }};
    if (view->attached(window, Steinberg::kPlatformTypeHWND) != Steinberg::kResultOk)
        return juce::Result::fail("the plugin could not attach its inactive editor view");
    const juce::ScopeGuard removeView {[&] { view->removed(); }};

    // Give plugins whose native child is attached asynchronously one turn to register its target.
    juce::MessageManager::getInstance()->runDispatchLoopUntil(200);
    Steinberg::ViewRect size {};
    if (view->getSize(&size) == Steinberg::kResultOk && size.getWidth() > 0 && size.getHeight() > 0) {
        SetWindowPos(window, nullptr, 0, 0, size.getWidth(), size.getHeight(),
                     SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER);
        view->onSize(&size);
    }
    pendingTarget = nullptr;
    MH_DisableHook(hook);
    if (receiver.target == nullptr || GetWindowThreadProcessId(receiver.window, nullptr) != GetCurrentThreadId())
        return juce::Result::fail("the plugin editor did not register a file target on its message thread");

    const auto delivered = deliverToTarget(receiver, file);
    if (delivered.wasOk())
        juce::MessageManager::getInstance()->runDispatchLoopUntil(250);
    return delivered;
}

} // namespace humhum_worker
