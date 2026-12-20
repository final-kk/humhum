#include <juce_audio_processors/juce_audio_processors.h>

// A deterministic two-bus processor for exercising the external VST3 ABI end to end.
class BusProbe final : public juce::AudioProcessor {
public:
    BusProbe() : AudioProcessor(BusesProperties()
        .withInput("Main", juce::AudioChannelSet::stereo(), true)
        .withInput("Key", juce::AudioChannelSet::stereo(), true)
        .withOutput("Main", juce::AudioChannelSet::stereo(), true)
        .withOutput("Return", juce::AudioChannelSet::stereo(), true)) {}

    const juce::String getName() const override { return "HumHum Bus Probe"; }
    void prepareToPlay(double, int) override {}
    void releaseResources() override {}
    bool isBusesLayoutSupported(const BusesLayout& layout) const override {
        if (layout.getMainInputChannelSet() != juce::AudioChannelSet::stereo()
            || layout.getMainOutputChannelSet() != juce::AudioChannelSet::stereo()) return false;
        for (const auto& set : layout.inputBuses)
            if (!set.isDisabled() && set != juce::AudioChannelSet::stereo()) return false;
        for (const auto& set : layout.outputBuses)
            if (!set.isDisabled() && set != juce::AudioChannelSet::stereo()) return false;
        return true;
    }
    void processBlock(juce::AudioBuffer<float>& audio, juce::MidiBuffer&) override {
        auto mainInput = getBusBuffer(audio, true, 0);
        auto key = getBusBuffer(audio, true, 1);
        auto mainOutput = getBusBuffer(audio, false, 0);
        auto aux = getBusBuffer(audio, false, 1);
        for (int channel = 0; channel < 2; ++channel) {
            for (int i = 0; i < audio.getNumSamples(); ++i) {
                const float dry = mainInput.getSample(channel, i);
                const float side = key.getNumChannels() > channel ? key.getSample(channel, i) : 0.0f;
                mainOutput.setSample(channel, i, side);
                if (aux.getNumChannels() > channel) aux.setSample(channel, i, dry);
            }
        }
    }
    double getTailLengthSeconds() const override { return 0; }
    bool acceptsMidi() const override { return false; }
    bool producesMidi() const override { return false; }
    bool isMidiEffect() const override { return false; }
    int getNumPrograms() override { return 1; }
    int getCurrentProgram() override { return 0; }
    void setCurrentProgram(int) override {}
    const juce::String getProgramName(int) override { return {}; }
    void changeProgramName(int, const juce::String&) override {}
    bool hasEditor() const override { return false; }
    juce::AudioProcessorEditor* createEditor() override { return nullptr; }
    void getStateInformation(juce::MemoryBlock&) override {}
    void setStateInformation(const void*, int) override {}
};
juce::AudioProcessor* JUCE_CALLTYPE createPluginFilter() { return new BusProbe(); }
