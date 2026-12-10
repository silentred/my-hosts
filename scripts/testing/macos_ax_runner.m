#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>

#include <math.h>
#include <unistd.h>

static const int kBlockedExit = 77;
static const int kUsageExit = 64;
static const int kFailureExit = 70;
static NSString *const kSetName = @"E2E Native";
static NSString *const kSavedContent = @"127.0.0.1 e2e-created.test\n";

typedef NS_ENUM(NSInteger, RunnerMode) {
    RunnerModeExercise,
    RunnerModeVerifyReopen,
};

typedef struct {
    pid_t pid;
    __unsafe_unretained NSString *fixtureRoot;
    __unsafe_unretained NSString *treeOutput;
    NSTimeInterval timeout;
    RunnerMode mode;
} Options;

static void Fail(NSString *message, int exitCode) {
    fprintf(stderr, "macOS AX E2E: %s\n", message.UTF8String);
    exit(exitCode);
}

static BOOL ParseOptions(NSArray<NSString *> *arguments, Options *options, NSString **error) {
    NSMutableDictionary<NSString *, NSString *> *values = [NSMutableDictionary dictionary];
    NSSet<NSString *> *keys = [NSSet setWithArray:@[
        @"--pid", @"--fixture-root", @"--tree-output", @"--timeout", @"--mode"
    ]];
    for (NSUInteger index = 0; index < arguments.count;) {
        NSString *key = arguments[index];
        if (![keys containsObject:key] || index + 1 >= arguments.count) {
            *error = @"invalid arguments";
            return NO;
        }
        values[key] = arguments[index + 1];
        index += 2;
    }

    NSInteger rawPID = 0;
    double timeout = 0;
    NSScanner *pidScanner = [NSScanner scannerWithString:values[@"--pid"] ?: @""];
    NSScanner *timeoutScanner = [NSScanner scannerWithString:values[@"--timeout"] ?: @""];
    BOOL validPID = [pidScanner scanInteger:&rawPID] && pidScanner.isAtEnd;
    BOOL validTimeout = [timeoutScanner scanDouble:&timeout] && timeoutScanner.isAtEnd;
    NSString *mode = values[@"--mode"];
    if (!validPID || rawPID <= 0 || values[@"--fixture-root"].length == 0 ||
        values[@"--tree-output"].length == 0 || !validTimeout || !isfinite(timeout) || timeout <= 0 ||
        (!([mode isEqualToString:@"exercise"] || [mode isEqualToString:@"verify-reopen"]))) {
        *error = @"required: --pid PID --fixture-root PATH --tree-output PATH --timeout SECONDS --mode exercise|verify-reopen";
        return NO;
    }
    options->pid = (pid_t)rawPID;
    options->fixtureRoot = values[@"--fixture-root"];
    options->treeOutput = values[@"--tree-output"];
    options->timeout = timeout;
    options->mode = [mode isEqualToString:@"exercise"] ? RunnerModeExercise : RunnerModeVerifyReopen;
    return YES;
}

static id Attribute(AXUIElementRef element, CFStringRef name) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(element, name, &value) != kAXErrorSuccess) {
        return nil;
    }
    return CFBridgingRelease(value);
}

static NSString *StringAttribute(AXUIElementRef element, CFStringRef name) {
    id value = Attribute(element, name);
    return [value isKindOfClass:NSString.class] ? value : nil;
}

static NSArray *Children(AXUIElementRef element) {
    id value = Attribute(element, kAXChildrenAttribute);
    return [value isKindOfClass:NSArray.class] ? value : @[];
}

static NSArray<NSString *> *ActionNames(AXUIElementRef element) {
    CFArrayRef names = NULL;
    if (AXUIElementCopyActionNames(element, &names) != kAXErrorSuccess) {
        return @[];
    }
    return CFBridgingRelease(names);
}

static NSArray<NSString *> *SemanticStrings(AXUIElementRef element) {
    NSArray *attributes = @[
        (__bridge NSString *)kAXIdentifierAttribute,
        (__bridge NSString *)kAXTitleAttribute,
        (__bridge NSString *)kAXDescriptionAttribute,
        (__bridge NSString *)kAXHelpAttribute,
        (__bridge NSString *)kAXValueAttribute,
        (__bridge NSString *)kAXRoleDescriptionAttribute,
    ];
    NSMutableArray<NSString *> *strings = [NSMutableArray array];
    for (NSString *attribute in attributes) {
        NSString *value = StringAttribute(element, (__bridge CFStringRef)attribute);
        if (value != nil) [strings addObject:value];
    }
    return strings;
}

static NSArray *AllElements(AXUIElementRef root) {
    NSMutableArray *found = [NSMutableArray array];
    NSMutableArray *pending = [NSMutableArray arrayWithObject:(__bridge id)root];
    while (pending.count > 0 && found.count < 2000) {
        id object = pending.lastObject;
        [pending removeLastObject];
        [found addObject:object];
        NSArray *children = Children((__bridge AXUIElementRef)object);
        for (id child in children.reverseObjectEnumerator) [pending addObject:child];
    }
    return found;
}

static BOOL IsSettable(AXUIElementRef element, CFStringRef attribute) {
    Boolean settable = false;
    return AXUIElementIsAttributeSettable(element, attribute, &settable) == kAXErrorSuccess && settable;
}

static AXUIElementRef FindElement(
    AXUIElementRef root,
    NSString *label,
    NSString *action,
    BOOL requireSettableValue,
    NSSet<NSString *> *roles
) {
    for (id object in AllElements(root)) {
        AXUIElementRef element = (__bridge AXUIElementRef)object;
        if (![SemanticStrings(element) containsObject:label]) continue;
        if (roles != nil && ![roles containsObject:StringAttribute(element, kAXRoleAttribute) ?: @""]) continue;
        if (action != nil && ![ActionNames(element) containsObject:action]) continue;
        if (requireSettableValue && !IsSettable(element, kAXValueAttribute)) continue;
        return element;
    }
    return NULL;
}

static AXUIElementRef WaitForElement(
    AXUIElementRef root,
    NSString *label,
    NSTimeInterval timeout,
    NSString *action,
    BOOL requireSettableValue,
    NSSet<NSString *> *roles,
    NSString **error
) {
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:timeout];
    do {
        AXUIElementRef element = FindElement(root, label, action, requireSettableValue, roles);
        if (element != NULL) return element;
        usleep(100000);
    } while (deadline.timeIntervalSinceNow > 0);
    *error = [NSString stringWithFormat:@"timed out waiting for AX element %@", label];
    return NULL;
}

static BOOL Press(AXUIElementRef element, NSString *label, NSString **error) {
    AXError result = AXUIElementPerformAction(element, kAXPressAction);
    if (result == kAXErrorSuccess) return YES;
    *error = [NSString stringWithFormat:@"AXPress failed for %@: %d", label, result];
    return NO;
}

static BOOL SetValue(NSString *value, AXUIElementRef element, NSString *label, NSString **error) {
    if (!IsSettable(element, kAXValueAttribute)) {
        *error = [NSString stringWithFormat:@"%@ AXValue is not settable", label];
        return NO;
    }
    AXError result = AXUIElementSetAttributeValue(element, kAXValueAttribute, (__bridge CFTypeRef)value);
    if (result == kAXErrorSuccess) return YES;
    *error = [NSString stringWithFormat:@"setting AXValue for %@ failed: %d", label, result];
    return NO;
}

static NSString *CurrentValue(AXUIElementRef element) {
    return StringAttribute(element, kAXValueAttribute);
}

static BOOL WaitForValue(
    NSString *expected,
    AXUIElementRef root,
    NSString *label,
    NSSet<NSString *> *roles,
    NSTimeInterval timeout,
    NSString **error
) {
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:timeout];
    do {
        AXUIElementRef element = FindElement(root, label, nil, NO, roles);
        if (element != NULL && [CurrentValue(element) isEqualToString:expected]) return YES;
        usleep(100000);
    } while (deadline.timeIntervalSinceNow > 0);
    *error = [NSString stringWithFormat:@"timed out waiting for %@ value %@", label, expected];
    return NO;
}

static NSDictionary *PersistedSet(NSString *root) {
    NSString *path = [root stringByAppendingPathComponent:@"store/config.json"];
    NSData *data = [NSData dataWithContentsOfFile:path];
    if (data == nil) return nil;
    NSDictionary *config = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    if (![config isKindOfClass:NSDictionary.class]) return nil;
    for (NSDictionary *set in config[@"sets"]) {
        if ([set[@"name"] isEqualToString:kSetName] && [set[@"content"] isKindOfClass:NSString.class]) {
            return set;
        }
    }
    return nil;
}

static BOOL WaitForPersistence(NSString *root, NSTimeInterval timeout, NSString **error) {
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:timeout];
    do {
        if ([PersistedSet(root)[@"content"] isEqualToString:kSavedContent]) return YES;
        usleep(100000);
    } while (deadline.timeIntervalSinceNow > 0);
    *error = @"timed out waiting for saved RecordSet in store/config.json";
    return NO;
}

static void AppendTree(AXUIElementRef element, NSUInteger depth, NSUInteger *count, NSMutableString *output) {
    if (depth > 16 || *count >= 2000) return;
    *count += 1;
    NSString *indent = [@"" stringByPaddingToLength:depth * 2 withString:@" " startingAtIndex:0];
    NSString *role = StringAttribute(element, kAXRoleAttribute) ?: @"?";
    NSString *values = [SemanticStrings(element) componentsJoinedByString:@", "];
    NSString *actions = [ActionNames(element) componentsJoinedByString:@","];
    [output appendFormat:@"%@%@ [%@] actions=[%@] valueSettable=%@\n",
        indent, role, values, actions, IsSettable(element, kAXValueAttribute) ? @"true" : @"false"];
    for (id child in Children(element)) {
        AppendTree((__bridge AXUIElementRef)child, depth + 1, count, output);
    }
}

static void DumpTree(AXUIElementRef root, NSString *path) {
    NSMutableString *output = [NSMutableString string];
    NSUInteger count = 0;
    AppendTree(root, 0, &count, output);
    [output writeToFile:path atomically:YES encoding:NSUTF8StringEncoding error:nil];
}

static BOOL Exercise(AXUIElementRef root, Options options, NSString **error) {
    NSSet *textRoles = [NSSet setWithArray:@[
        (__bridge NSString *)kAXTextAreaRole, (__bridge NSString *)kAXTextFieldRole
    ]];
    if (WaitForElement(root, @"系统 Hosts", options.timeout, nil, NO, nil, error) == NULL) return NO;
    AXUIElementRef raw = WaitForElement(root, @"原文", options.timeout, (__bridge NSString *)kAXPressAction, NO, nil, error);
    if (raw == NULL || !Press(raw, @"原文", error)) return NO;
    AXUIElementRef currentEditor = WaitForElement(
        root, @"Hosts 内容", options.timeout, nil, NO, textRoles, error
    );
    if (currentEditor == NULL) return NO;
    if (![CurrentValue(currentEditor) containsString:@"localhost"]) {
        *error = @"Current editor did not expose the isolated fixture content";
        return NO;
    }
    if (IsSettable(currentEditor, kAXValueAttribute)) {
        *error = @"Current editor AXValue is settable; expected read-only";
        return NO;
    }

    AXUIElementRef add = WaitForElement(root, @"新建记录集", options.timeout, (__bridge NSString *)kAXPressAction, NO, nil, error);
    if (add == NULL || !Press(add, @"新建记录集", error)) return NO;
    AXUIElementRef nameInput = WaitForElement(
        root, @"记录集名称", options.timeout, nil, YES, textRoles, error
    );
    if (nameInput == NULL || !SetValue(kSetName, nameInput, @"记录集名称", error) ||
        !WaitForValue(kSetName, root, @"记录集名称", textRoles, options.timeout, error)) return NO;

    AXUIElementRef create = WaitForElement(
        root, @"创建", options.timeout, (__bridge NSString *)kAXPressAction, NO, nil, error
    );
    if (create == NULL || !Press(create, @"创建", error)) return NO;

    AXUIElementRef row = WaitForElement(
        root, kSetName, options.timeout, (__bridge NSString *)kAXPressAction, NO, nil, error
    );
    if (row == NULL || !Press(row, kSetName, error)) return NO;

    AXUIElementRef editor = WaitForElement(
        root, @"Hosts 内容", options.timeout, nil, YES, textRoles, error
    );
    if (editor == NULL || !SetValue(kSavedContent, editor, @"Hosts 内容", error) ||
        !WaitForValue(kSavedContent, root, @"Hosts 内容", textRoles, options.timeout, error)) return NO;

    AXUIElementRef language = WaitForElement(
        root, @"界面语言", options.timeout, (__bridge NSString *)kAXPressAction, NO, nil, error
    );
    if (language == NULL || !Press(language, @"界面语言", error)) return NO;
    AXUIElementRef english = WaitForElement(
        root, @"English", options.timeout, (__bridge NSString *)kAXPressAction, NO, nil, error
    );
    if (english == NULL || !Press(english, @"English", error) ||
        !WaitForValue(kSavedContent, root, @"Hosts content", textRoles, options.timeout, error)) return NO;
    AXUIElementRef save = WaitForElement(
        root, @"Save changes", options.timeout, (__bridge NSString *)kAXPressAction, NO, nil, error
    );
    return save != NULL && Press(save, @"Save changes", error) &&
        WaitForPersistence(options.fixtureRoot, options.timeout, error);
}

static BOOL VerifyReopen(AXUIElementRef root, Options options, NSString **error) {
    NSSet *textRoles = [NSSet setWithArray:@[
        (__bridge NSString *)kAXTextAreaRole, (__bridge NSString *)kAXTextFieldRole
    ]];
    AXUIElementRef row = WaitForElement(
        root, kSetName, options.timeout, (__bridge NSString *)kAXPressAction, NO, nil, error
    );
    return row != NULL && Press(row, kSetName, error) &&
        WaitForValue(kSavedContent, root, @"Hosts content", textRoles, options.timeout, error);
}

static BOOL RunSelfCheck(NSString **error) {
    Options options;
    if (!ParseOptions(@[
        @"--pid", @"123", @"--fixture-root", @"/tmp/fixture",
        @"--tree-output", @"/tmp/tree.txt", @"--timeout", @"1.5", @"--mode", @"exercise"
    ], &options, error)) return NO;
    if (ParseOptions(@[
        @"--pid", @"123", @"--fixture-root", @"/tmp/fixture",
        @"--tree-output", @"/tmp/tree.txt", @"--timeout", @"nan", @"--mode", @"exercise"
    ], &options, error)) {
        *error = @"non-finite timeout was accepted";
        return NO;
    }
    if (ParseOptions(@[
        @"--pid", @"123junk", @"--fixture-root", @"/tmp/fixture",
        @"--tree-output", @"/tmp/tree.txt", @"--timeout", @"1", @"--mode", @"exercise"
    ], &options, error)) {
        *error = @"malformed PID was accepted";
        return NO;
    }

    NSString *root = [NSTemporaryDirectory() stringByAppendingPathComponent:
        [@"my-hosts-ax-self-check-" stringByAppendingString:NSUUID.UUID.UUIDString]];
    NSString *store = [root stringByAppendingPathComponent:@"store"];
    if (![NSFileManager.defaultManager createDirectoryAtPath:store
                                  withIntermediateDirectories:YES attributes:nil error:nil]) {
        *error = @"failed to create self-check fixture";
        return NO;
    }
    NSDictionary *config = @{ @"sets": @[@{ @"name": kSetName, @"content": kSavedContent }] };
    NSData *data = [NSJSONSerialization dataWithJSONObject:config options:0 error:nil];
    BOOL wrote = [data writeToFile:[store stringByAppendingPathComponent:@"config.json"] atomically:YES];
    BOOL parsed = [PersistedSet(root)[@"content"] isEqualToString:kSavedContent];
    [NSFileManager.defaultManager removeItemAtPath:root error:nil];
    if (!wrote || !parsed) {
        *error = @"fixture persistence parser rejected a valid saved set";
        return NO;
    }
    return YES;
}

int main(int argc, const char *argv[]) {
    @autoreleasepool {
        NSMutableArray<NSString *> *arguments = [NSMutableArray array];
        for (int index = 1; index < argc; index++) {
            [arguments addObject:[NSString stringWithUTF8String:argv[index]]];
        }
        if ([arguments isEqualToArray:@[@"--self-check"]]) {
            NSString *error = nil;
            if (!RunSelfCheck(&error)) Fail([@"self-check failed: " stringByAppendingString:error], kFailureExit);
            puts("macOS AX runner self-check passed");
            return 0;
        }
        if ([arguments isEqualToArray:@[@"--preflight"]]) {
            if (!AXIsProcessTrusted()) {
                Fail([NSString stringWithFormat:
                    @"BLOCKED: Accessibility permission is missing for %s; no prompt was requested and no app was launched", argv[0]],
                    kBlockedExit);
            }
            puts("macOS AX runner Accessibility preflight passed");
            return 0;
        }
        if (!AXIsProcessTrusted()) {
            Fail([NSString stringWithFormat:
                @"BLOCKED: Accessibility permission is missing for %s; no prompt was requested", argv[0]],
                kBlockedExit);
        }

        Options options;
        NSString *error = nil;
        if (!ParseOptions(arguments, &options, &error)) Fail(error, kUsageExit);
        if ([NSRunningApplication runningApplicationWithProcessIdentifier:options.pid] == nil) {
            Fail([NSString stringWithFormat:@"target PID %d is not a running macOS application", options.pid], kFailureExit);
        }

        AXUIElementRef application = AXUIElementCreateApplication(options.pid);
        AXUIElementSetMessagingTimeout(application, (float)MIN(options.timeout, 5.0));
        NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:options.timeout];
        while (Children(application).count == 0 && deadline.timeIntervalSinceNow > 0) usleep(100000);
        BOOL passed = options.mode == RunnerModeExercise
            ? Exercise(application, options, &error)
            : VerifyReopen(application, options, &error);
        DumpTree(application, options.treeOutput);
        CFRelease(application);
        if (!passed) {
            Fail([NSString stringWithFormat:@"%@; AX tree: %@", error, options.treeOutput], kFailureExit);
        }
        puts(options.mode == RunnerModeExercise
            ? "macOS AX runner exercise passed"
            : "macOS AX runner verify-reopen passed");
        return 0;
    }
}
