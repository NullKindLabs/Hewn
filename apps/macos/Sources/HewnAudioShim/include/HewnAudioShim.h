#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

/// Installs an input-node tap inside an `@try/@catch` block because AVFAudio raises
/// Objective-C exceptions (uncatchable from Swift) on transient sample-rate mismatches.
BOOL HewnInstallTapSafely(
    AVAudioInputNode *inputNode,
    AVAudioNodeBus bus,
    AVAudioFrameCount bufferSize,
    AVAudioFormat * _Nullable format,
    AVAudioNodeTapBlock tapBlock,
    NSError * _Nullable * _Nullable error
);

NS_ASSUME_NONNULL_END
