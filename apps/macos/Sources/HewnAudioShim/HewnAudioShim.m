#import "HewnAudioShim.h"

BOOL HewnInstallTapSafely(
    AVAudioInputNode *inputNode,
    AVAudioNodeBus bus,
    AVAudioFrameCount bufferSize,
    AVAudioFormat * _Nullable format,
    AVAudioNodeTapBlock tapBlock,
    NSError * _Nullable * _Nullable error
) {
    @try {
        [inputNode installTapOnBus:bus bufferSize:bufferSize format:format block:tapBlock];
        return YES;
    } @catch (NSException *exception) {
        if (error != NULL) {
            NSString *reason = exception.reason ?: exception.name;
            *error = [NSError errorWithDomain:@"HewnAudio"
                                         code:5
                                     userInfo:@{NSLocalizedDescriptionKey: reason}];
        }
        return NO;
    }
}
