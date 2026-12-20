import "@fontsource-variable/inter";
import "@fontsource/jetbrains-mono/400.css";
import "@fontsource/jetbrains-mono/500.css";
import "@fontsource/jetbrains-mono/600.css";
import "@fontsource/noto-sans-sc/400.css";
import "@fontsource/noto-sans-sc/500.css";
import "@fontsource/noto-sans-sc/600.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { initializeUiSettings, onUiSettings, uiSettings } from "./services/uiSettings";
import { applyLocale, type Locale } from "./i18n/index.ts";
import { LanguageChooser, StartupError } from "./i18n/Language";
import "./index.css";

// Suppress WebView menus even during startup and in detached windows.
window.addEventListener("contextmenu", event => event.preventDefault(), true);

const root = createRoot(document.getElementById("root")!);
let Desktop: typeof import("./bootstrap").Desktop | undefined;
let previous: Locale | undefined;

function render() {
  root.render(
    <StrictMode>
      {Desktop && <Desktop />}
      {!uiSettings().locale && <LanguageChooser />}
    </StrictMode>
  );
}

function fail(error: unknown, settings = false) {
  root.render(<StartupError error={error} message={settings ? "errors.readUi" : "common.startupFailed"} />);
}

async function syncLanguage() {
  const { locale } = uiSettings();
  previous = locale;
  if (locale) {
    applyLocale(locale);
    // Delay workbench side effects (including startup requests) until first selection.
    Desktop ??= (await import("./bootstrap")).Desktop;
  }
  render();
}

void initializeUiSettings().then(() => {
  onUiSettings(({ locale }) => {
    if (previous !== locale) void syncLanguage().catch(fail);
  });
  return syncLanguage().catch(fail);
}, error => fail(error, true));
