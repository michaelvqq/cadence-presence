// Includes the production constructor, send and query functions. All events go
// to this process; this fixture never enumerates Music or Spotify.
#define MQ_NO_MAIN
#import "../../src/platform/media_query.m"
#include <assert.h>
#include <signal.h>
#include <unistd.h>
#include <libproc.h>

typedef struct {
    int descriptors;
    unsigned int threads;
    uint64_t resident;
} NativeResources;

static NativeResources resources(void) {
    struct proc_taskinfo task;
    int count = proc_pidinfo(getpid(), PROC_PIDTASKINFO, 0, &task, sizeof(task));
    assert(count == sizeof(task));
    struct proc_fdinfo fds[1024];
    count = proc_pidinfo(getpid(), PROC_PIDLISTFDS, 0, fds, sizeof(fds));
    assert(count > 0 && (size_t)count < sizeof(fds));
    return (NativeResources){count / (int)sizeof(fds[0]), task.pti_threadnum, task.pti_resident_size};
}

@interface Receiver : NSObject
@property int calls;
@property int failAt;
@property int code;
@property OSType state;
@end
@implementation Receiver
- (void)get:(NSAppleEventDescriptor *)event reply:(NSAppleEventDescriptor *)reply {
    self.calls++;
    assert(event.eventClass == 'core' && event.eventID == 'getd');
    NSAppleEventDescriptor *address = [event attributeDescriptorForKeyword:'addr'];
    assert(address.descriptorType == 'kpid');
    pid_t pid = 0;
    [address.data getBytes:&pid length:sizeof(pid)];
    assert(pid == getpid());
    NSAppleEventDescriptor *spec = [event paramDescriptorForKeyword:'----'];
    assert(spec.descriptorType == 'obj ');
    assert([spec descriptorForKeyword:'want'].typeCodeValue == 'prop');
    assert([spec descriptorForKeyword:'form'].enumCodeValue == 'prop');
    OSType codes[] = {'pPlS', 'pnam', 'pArt', 'pAlb', 'pDur', 'pPos'};
    OSType property = [spec descriptorForKeyword:'seld'].typeCodeValue;
    assert(self.calls >= 1 && self.calls <= 6);
    assert(property == codes[self.calls - 1]);
    NSAppleEventDescriptor *container = [spec descriptorForKeyword:'from'];
    if (self.calls > 1 && self.calls < 6) {
        assert([container descriptorForKeyword:'seld'].typeCodeValue == 'pTrk');
        assert([container descriptorForKeyword:'from'].descriptorType == 'null');
    } else {
        assert(container.descriptorType == 'null');
    }
    if (self.calls == self.failAt) {
        [reply setParamDescriptor:[NSAppleEventDescriptor descriptorWithInt32:self.code] forKeyword:'errn'];
        return;
    }
    NSAppleEventDescriptor *value;
    if (property == 'pPlS') value = [NSAppleEventDescriptor descriptorWithEnumCode:self.state];
    else if (property == 'pDur') value = [NSAppleEventDescriptor descriptorWithDouble:180000];
    else if (property == 'pPos') value = [NSAppleEventDescriptor descriptorWithDouble:30.5];
    else value = [NSAppleEventDescriptor descriptorWithString:@"\"雪\"\n| 🎵"];
    [reply setParamDescriptor:value forKeyword:'----'];
}
@end

@interface FaultQuery : MQQuery
@property int calls;
@property int failAt;
@property int code;
@end
@implementation FaultQuery
- (NSAppleEventDescriptor *)send:(NSAppleEventDescriptor *)event
                        options:(NSAppleEventSendOptions)options error:(NSError **)error {
    self.calls++;
    assert(event.eventClass == 'core' && event.eventID == 'getd');
    assert([event attributeDescriptorForKeyword:'addr'].descriptorType == 'kpid');
    assert((options & NSAppleEventSendWaitForReply) == NSAppleEventSendWaitForReply);
    assert(options & NSAppleEventSendNeverInteract);
    assert(!!(options & kAEDoNotPromptForUserConsent) == self.noPrompt);
    if (self.calls == self.failAt) {
        *error = [NSError errorWithDomain:@"synthetic domain must not be logged" code:self.code
            userInfo:@{NSLocalizedDescriptionKey: @"synthetic metadata must not be logged"}];
        return nil;
    }
    return [event sendEventWithOptions:options timeout:1.0 error:error];
}
@end

static MQQuery *query(void) {
    return [[MQQuery alloc] initWithTarget:[NSAppleEventDescriptor descriptorWithProcessIdentifier:getpid()]
                                noPrompt:YES];
}

int main(void) {
    alarm(25);
    @autoreleasepool {
        Receiver *receiver = [Receiver new];
        receiver.state = 'kPSP';
        [[NSAppleEventManager sharedAppleEventManager] setEventHandler:receiver
            andSelector:@selector(get:reply:) forEventClass:'core' andEventID:'getd'];
        NativeResources before = {0}, after = {0};
        __weak MQQuery *weakQuery = nil;
        __weak NSDictionary *weakSnapshot = nil;
        __weak NSData *weakJSON = nil;
        for (int iteration = 0; iteration < 512; iteration++) {
            @autoreleasepool {
                receiver.calls = 0;
                MQQuery *q = query();
                double before = NSDate.date.timeIntervalSince1970;
                NSDictionary *snapshot = [q snapshot];
                assert(snapshot && !q.failureCode && receiver.calls == 6);
                assert([snapshot[@"title"] isEqualToString:@"\"雪\"\n| 🎵"]);
                assert([snapshot[@"artist"] isEqual:snapshot[@"title"]]);
                assert([snapshot[@"album"] isEqual:snapshot[@"title"]]);
                assert([snapshot[@"state"] isEqual:@"playing"]);
                assert([snapshot[@"duration"] doubleValue] == 180000);
                assert([snapshot[@"position"] doubleValue] == 30.5);
                double observed = [snapshot[@"observed_at_unix_seconds"] doubleValue];
                assert(observed >= before && observed <= NSDate.date.timeIntervalSince1970);
                NSData *json = MQJSON(snapshot);
                assert(json);
                assert([[NSJSONSerialization JSONObjectWithData:json options:0 error:NULL] isEqual:snapshot]);
                // Lifetime oracle: the query object, its snapshot dictionary and
                // the serialized JSON must die after the pool drains; interior
                // descriptors/strings are covered only by the external scan.
                weakQuery = q;
                weakSnapshot = snapshot;
                weakJSON = json;
            }
            assert(weakQuery == nil);
            assert(weakSnapshot == nil);
            assert(weakJSON == nil);
            if (iteration == 31) before = resources(); // Warm Foundation/AE caches.
            if (iteration == 511) after = resources();
        }
        assert(before.descriptors == after.descriptors && before.threads == after.threads);
        // Gross-runaway ceiling only; retention is proven by the weak references
        // above and the external leaks scan, not by an RSS delta.
        assert(after.resident < 256ULL * 1024 * 1024);
        fprintf(stderr, "native_queries=512 native_gets=3072 fd_before=%d fd_after=%d threads_before=%u threads_after=%u rss_before=%llu rss_after=%llu\n",
            before.descriptors, after.descriptors, before.threads, after.threads,
            (unsigned long long)before.resident, (unsigned long long)after.resident);
        NSArray *stages = @[@"state", @"title", @"artist", @"album", @"duration", @"position"];
        for (int ordinal = 1; ordinal <= 6; ordinal++) {
            for (NSNumber *code in @[@(-1743), @(-1744), @(-1712), @(-600), @(-609)]) {
                for (NSNumber *noPrompt in @[@YES, @NO]) {
                    receiver.calls = 0;
                    FaultQuery *q = [[FaultQuery alloc] initWithTarget:
                        [NSAppleEventDescriptor descriptorWithProcessIdentifier:getpid()] noPrompt:noPrompt.boolValue];
                    q.failAt = ordinal; q.code = code.intValue;
                    assert(![q snapshot]);
                    assert(q.calls == ordinal && q.failureCode == code.intValue);
                    assert([q.stage isEqual:stages[ordinal - 1]]);
                }
            }
            // A zero NSError code carries no diagnostic. On required reads it maps
            // to a stable -1700; optional reads keep their documented missing-field
            // semantics instead of fabricating a code-zero success.
            receiver.calls = 0;
            FaultQuery *q = [[FaultQuery alloc] initWithTarget:
                [NSAppleEventDescriptor descriptorWithProcessIdentifier:getpid()] noPrompt:YES];
            q.failAt = ordinal; q.code = 0;
            if (ordinal <= 2) {
                assert(![q snapshot]);
                assert(q.calls == ordinal && q.failureCode == -1700);
                assert([q.stage isEqual:stages[ordinal - 1]]);
            } else {
                // Zero-value reply error on an optional field: keep documented
                // missing-field semantics and do not surface a fabricated failure.
                // Forward through the real send so the receiver still sees every
                // event; only its errn payload is a zero code at this ordinal.
                q.failAt = 0;
                receiver.calls = 0; receiver.failAt = ordinal; receiver.code = 0;
                NSDictionary *snapshot = [q snapshot];
                receiver.failAt = 0;
                assert(snapshot && !q.failureCode);
                NSString *key = @[@"artist", @"album", @"duration", @"position"][ordinal - 3];
                if (ordinal < 5) assert([snapshot[key] isEqual:@""]);
                else assert(!snapshot[key]);
            }
        }
        for (int ordinal = 1; ordinal <= 6; ordinal++) {
            for (NSNumber *code in @[@(-1743), @(-1744), @(-1712), @(-600), @(-609)]) {
                receiver.calls = 0; receiver.failAt = ordinal; receiver.code = code.intValue;
                MQQuery *q = query();
                assert(![q snapshot]);
                assert(q.failureCode == code.intValue);
                assert([q.stage isEqual:stages[ordinal - 1]]);
                assert(receiver.calls == ordinal); // No retry/retarget, including exit.
                NSDictionary *failure = MQFailure(q.failureCode, q.stage);
                assert([failure[@"error"][@"code"] intValue] == code.intValue);
                assert([failure[@"error"][@"stage"] isEqual:q.stage]);
            }
        }
        for (int ordinal = 3; ordinal <= 6; ordinal++) {
            for (NSNumber *code in @[@(-1728), @(-1700)]) {
                receiver.calls = 0; receiver.failAt = ordinal; receiver.code = code.intValue;
                MQQuery *q = query();
                NSDictionary *snapshot = [q snapshot];
                assert(snapshot && receiver.calls == 6 && !q.failureCode);
                NSString *key = @[@"artist", @"album", @"duration", @"position"][ordinal - 3];
                if (ordinal < 5) assert([snapshot[key] isEqual:@""]);
                else assert(!snapshot[key]);
            }
        }
        receiver.failAt = 0;
        for (NSNumber *state in @[@((OSType)'kPSp'), @((OSType)'kPSS'), @((OSType)'xxxx')]) {
            receiver.calls = 0; receiver.state = state.unsignedIntValue;
            MQQuery *q = query();
            NSDictionary *snapshot = [q snapshot];
            if (receiver.state == 'xxxx') {
                assert(!snapshot && q.failureCode == -1700 && receiver.calls == 1);
            } else {
                assert([snapshot[@"state"] isEqual:receiver.state == 'kPSp' ? @"paused" : @"stopped"]);
                assert(receiver.calls == (receiver.state == 'kPSp' ? 6 : 1));
            }
        }
        MQQuery *invalid = [[MQQuery alloc] initWithTarget:[NSAppleEventDescriptor descriptorWithString:@"invalid"]
                                                  noPrompt:YES];
        receiver.calls = 0;
        assert(![invalid snapshot] && invalid.failureCode == -1700 && receiver.calls == 0);
        NSDictionary *absent = MQPlayer(@"invalid.cadence.synthetic.7c657057-26ee-483a-888f-8bb187204526", YES);
        assert([absent[@"running"] isEqual:@NO]);
        assert(![NSRunningApplication runningApplicationsWithBundleIdentifier:
            @"invalid.cadence.synthetic.7c657057-26ee-483a-888f-8bb187204526"].count);
        [[NSAppleEventManager sharedAppleEventManager] removeEventHandlerForEventClass:'core' andEventID:'getd'];
        puts("native synthetic regressions passed");
    }
    return 0;
}
