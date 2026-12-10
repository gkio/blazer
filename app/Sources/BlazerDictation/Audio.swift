// Mic capture: hardware format -> 24 kHz mono Int16 chunks + a 0...1 level for the indicator.
import Accelerate
import AVFoundation

let pcm24k = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 24_000, channels: 1, interleaved: true)!

func convert(_ buf: AVAudioPCMBuffer, _ conv: AVAudioConverter) -> Data? {
    let cap = AVAudioFrameCount(Double(buf.frameLength) * pcm24k.sampleRate / buf.format.sampleRate) + 64
    guard let out = AVAudioPCMBuffer(pcmFormat: pcm24k, frameCapacity: cap) else { return nil }
    var fed = false
    var err: NSError?
    // .noDataNow (not .endOfStream) keeps resampler state across chunks.
    conv.convert(to: out, error: &err) { _, status in
        if fed { status.pointee = .noDataNow; return nil }
        fed = true
        status.pointee = .haveData
        return buf
    }
    guard err == nil, out.frameLength > 0 else { return nil }
    return Data(bytes: out.int16ChannelData![0], count: Int(out.frameLength) * 2)
}

func makeConverter(from fmt: AVAudioFormat) throws -> AVAudioConverter {
    guard let conv = AVAudioConverter(from: fmt, to: pcm24k) else { throw DictationError.mic("unsupported format \(fmt)") }
    conv.downmix = true
    return conv
}

/// RMS of channel 0 mapped to 0...1 (-55 dBFS -> 0, -20 dBFS -> 1). Built-in mic speech measured -50…-25 dBFS.
func rmsLevel(_ buf: AVAudioPCMBuffer) -> Float {
    guard let ch = buf.floatChannelData, buf.frameLength > 0 else { return 0 }
    var rms: Float = 0
    vDSP_rmsqv(ch[0], 1, &rms, vDSP_Length(buf.frameLength))
    return min(max((20 * log10(max(rms, 1e-7)) + 55) / 35, 0), 1)
}

/// All AVAudioEngine calls run on a private serial queue: engine.start() blocked the main
/// thread for 100–1100 ms (measured), which froze the UI and delayed key events.
final class Recorder {
    private let engine = AVAudioEngine()
    private let queue = DispatchQueue(label: "blazer.dictation.audio", qos: .userInteractive)

    /// Pay the one-time engine setup cost at launch instead of on the first press (mic stays off).
    func prewarm() {
        queue.async { [engine] in
            _ = engine.inputNode.outputFormat(forBus: 0)
            engine.prepare()
        }
    }

    /// `onPCM`: 24 kHz chunk + level (transcription, pill).
    func start(onPCM: @escaping (Data, Float) -> Void, onError: @escaping (Error) -> Void) {
        queue.async { [self] in
            do {
                let input = engine.inputNode
                let fmt = input.outputFormat(forBus: 0)  // tap in hardware format; a mismatched format crashes
                guard fmt.sampleRate > 0 else { throw DictationError.mic("no input device") }
                let conv = try makeConverter(from: fmt)
                input.installTap(onBus: 0, bufferSize: 1024, format: fmt) { buf, _ in
                    let lvl = rmsLevel(buf)
                    if let d = convert(buf, conv) { onPCM(d, lvl) }
                }
                engine.prepare()
                do { try engine.start() } catch { input.removeTap(onBus: 0); throw DictationError.mic(error.localizedDescription) }
                mark("mic engine started")
            } catch {
                onError(error)
            }
        }
    }

    func stop(then: @escaping () -> Void) {
        queue.async { [self] in
            engine.inputNode.removeTap(onBus: 0)
            engine.stop()
            DispatchQueue.main.async(execute: then)
        }
    }
}
