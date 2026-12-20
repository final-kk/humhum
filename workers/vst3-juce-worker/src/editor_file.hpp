#pragma once

#include <juce_audio_processors/juce_audio_processors.h>

namespace humhum_worker {

juce::Result deliverEditorFile(juce::AudioPluginInstance& instance, const juce::File& file);

}
