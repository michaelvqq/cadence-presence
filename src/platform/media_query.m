// Standalone read-only, process-pinned AppleEvent boundary. No scripting runtime.
#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#include <math.h>

static NSAppleEventDescriptor *MQProperty(OSType property, NSAppleEventDescriptor *container) {
    NSAppleEventDescriptor *spec = [NSAppleEventDescriptor recordDescriptor];
    [spec setDescriptor:[NSAppleEventDescriptor descriptorWithTypeCode:'prop'] forKeyword:'want'];
    [spec setDescriptor:[NSAppleEventDescriptor descriptorWithEnumCode:'prop'] forKeyword:'form'];
    [spec setDescriptor:[NSAppleEventDescriptor descriptorWithTypeCode:property] forKeyword:'seld'];
    [spec setDescriptor:container forKeyword:'from'];
    return [spec coerceToDescriptorType:'obj '];
}

static NSAppleEventDescriptor *MQEvent(NSAppleEventDescriptor *target, OSType property,
                                      NSAppleEventDescriptor *container) {
    if (target.descriptorType != 'kpid') return nil;
    NSAppleEventDescriptor *event = [NSAppleEventDescriptor appleEventWithEventClass:'core'
        eventID:'getd' targetDescriptor:target returnID:kAutoGenerateReturnID transactionID:0];
    [event setParamDescriptor:MQProperty(property, container) forKeyword:'----'];
    return event;
}

static NSDictionary *MQFailure(NSInteger code, NSString *stage) {
    return @{@"error": @{@"code": @(code), @"stage": stage}};
}

static NSData *MQJSON(NSDictionary *payload) {
    NSError *error = nil;
    NSData *data = [NSJSONSerialization dataWithJSONObject:payload options:0 error:&error];
    return error ? nil : data;
}

@interface MQQuery : NSObject
@property(readonly) NSAppleEventDescriptor *target;
@property(readonly) BOOL noPrompt;
@property NSInteger failureCode;
@property(copy) NSString *stage;
- (instancetype)initWithTarget:(NSAppleEventDescriptor *)target noPrompt:(BOOL)noPrompt;
- (NSDictionary *)snapshot;
- (NSAppleEventDescriptor *)send:(NSAppleEventDescriptor *)event
                        options:(NSAppleEventSendOptions)options error:(NSError **)error;
@end

@implementation MQQuery
- (NSAppleEventDescriptor *)send:(NSAppleEventDescriptor *)event
                        options:(NSAppleEventSendOptions)options error:(NSError **)error {
    return [event sendEventWithOptions:options timeout:1.0 error:error];
}

- (instancetype)initWithTarget:(NSAppleEventDescriptor *)target noPrompt:(BOOL)noPrompt {
    if ((self = [super init])) {
        _target = target;
        _noPrompt = noPrompt;
        _stage = @"state";
    }
    return self;
}

- (NSAppleEventDescriptor *)read:(OSType)property container:(NSAppleEventDescriptor *)container
                          stage:(NSString *)stage {
    self.stage = stage;
    NSAppleEventDescriptor *event = MQEvent(self.target, property, container);
    if (!event) { self.failureCode = -1700; return nil; }
    NSError *error = nil;
    NSAppleEventSendOptions options = NSAppleEventSendWaitForReply | NSAppleEventSendNeverInteract;
    // Normal polling retains system-managed user consent. Explicit diagnostics
    // suppress consent prompts using the dedicated flag, not NeverInteract alone.
    if (self.noPrompt) options |= kAEDoNotPromptForUserConsent;
    NSAppleEventDescriptor *reply = [self send:event options:options error:&error];
    if (error || !reply) {
        // A zero NSError code carries no diagnostic; map it to a stable code.
        self.failureCode = (error && error.code != 0) ? error.code : -1700;
        return nil;
    }
    NSAppleEventDescriptor *replyError = [reply paramDescriptorForKeyword:'errn'];
    if (replyError && replyError.int32Value != 0) {
        self.failureCode = replyError.int32Value;
        return nil;
    }
    NSAppleEventDescriptor *value = [reply paramDescriptorForKeyword:'----'];
    if (!value) self.failureCode = -1700;
    return value;
}

- (NSString *)text:(OSType)property container:(NSAppleEventDescriptor *)container
              stage:(NSString *)stage optional:(BOOL)optional {
    NSAppleEventDescriptor *value = [self read:property container:container stage:stage];
    NSString *text = value.stringValue;
    if (!text && !self.failureCode) self.failureCode = -1700;
    if (optional && (self.failureCode == -1728 || self.failureCode == -1700)) {
        self.failureCode = 0;
        return @"";
    }
    return text;
}

- (NSNumber *)timing:(OSType)property container:(NSAppleEventDescriptor *)container stage:(NSString *)stage {
    NSAppleEventDescriptor *value = [self read:property container:container stage:stage];
    if (self.failureCode == -1728 || self.failureCode == -1700) self.failureCode = 0;
    if (!value) return nil;
    NSAppleEventDescriptor *number = [value coerceToDescriptorType:'doub'];
    double seconds = number.doubleValue;
    return number && isfinite(seconds) && seconds >= 0 ? @(seconds) : nil;
}

- (NSDictionary *)snapshot {
    NSAppleEventDescriptor *root = [NSAppleEventDescriptor nullDescriptor];
    NSAppleEventDescriptor *state = [self read:'pPlS' container:root stage:@"state"];
    if (self.failureCode) return nil;
    if (state.enumCodeValue == 'kPSS') return @{@"running": @YES, @"state": @"stopped"};
    NSString *stateText = state.enumCodeValue == 'kPSP' ? @"playing" :
                          state.enumCodeValue == 'kPSp' ? @"paused" : nil;
    if (!stateText) { self.failureCode = -1700; return nil; }
    NSAppleEventDescriptor *track = MQProperty('pTrk', root);
    NSString *title = [self text:'pnam' container:track stage:@"title" optional:NO];
    if (self.failureCode) return nil;
    NSString *artist = [self text:'pArt' container:track stage:@"artist" optional:YES];
    if (self.failureCode) return nil;
    NSString *album = [self text:'pAlb' container:track stage:@"album" optional:YES];
    if (self.failureCode) return nil;
    NSNumber *duration = [self timing:'pDur' container:track stage:@"duration"];
    if (self.failureCode) return nil;
    NSNumber *position = [self timing:'pPos' container:root stage:@"position"];
    // Anchor immediately after the position observation, before serialization.
    NSNumber *observed = @(NSDate.date.timeIntervalSince1970);
    if (self.failureCode) return nil;
    NSMutableDictionary *payload = [@{@"running": @YES, @"state": stateText,
        @"title": title, @"artist": artist, @"album": album, @"observed_at_unix_seconds": observed} mutableCopy];
    if (duration) payload[@"duration"] = duration;
    if (position) payload[@"position"] = position;
    return payload;
}
@end

static NSDictionary *MQPlayer(NSString *bundle, BOOL noPrompt) {
    NSArray<NSRunningApplication *> *apps = [NSRunningApplication runningApplicationsWithBundleIdentifier:bundle];
    NSRunningApplication *app = apps.firstObject;
    pid_t pid = app.processIdentifier;
    if (!app || pid < 1 || app.terminated) return @{@"running": @NO};
    // Capture once. Neither a failed GET nor an exiting process causes lookup again.
    MQQuery *query = [[MQQuery alloc] initWithTarget:
        [NSAppleEventDescriptor descriptorWithProcessIdentifier:pid] noPrompt:noPrompt];
    @try {
        NSDictionary *snapshot = [query snapshot];
        return snapshot ?: MQFailure(query.failureCode ?: -1700, query.stage);
    } @catch (NSException *exception) {
        (void)exception; // Never disclose localized descriptions or descriptor data.
        return MQFailure(-1700, query.stage);
    }
}

#ifndef MQ_NO_MAIN
int main(int argc, const char **argv) {
    @autoreleasepool {
        NSDictionary *payload;
        @try {
            BOOL noPrompt = argc == 3 && strcmp(argv[2], "--no-prompt") == 0;
            if ((argc != 2 && !noPrompt) ||
                (strcmp(argv[1], "music") != 0 && strcmp(argv[1], "spotify") != 0)) {
                payload = MQFailure(-1700, @"lookup");
            } else {
                payload = MQPlayer(strcmp(argv[1], "music") == 0 ? @"com.apple.Music" : @"com.spotify.client", noPrompt);
            }
        } @catch (NSException *exception) {
            (void)exception;
            payload = MQFailure(-1700, @"lookup");
        }
        NSData *data;
        @try { data = MQJSON(payload); }
        @catch (NSException *exception) { (void)exception; data = nil; }
        if (!data) { payload = MQFailure(-1700, @"serialization"); data = MQJSON(payload); }
        if (!data || data.length > 64 * 1024) {
            payload = MQFailure(-1700, @"serialization");
            data = MQJSON(payload);
        }
        if (!data || fwrite(data.bytes, 1, data.length, stdout) != data.length) return 1;
        return payload[@"error"] ? 1 : 0;
    }
}
#endif
