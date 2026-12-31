#import "ui.h"
#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreText/CoreText.h>
#import <ImageIO/ImageIO.h>
#import <objc/runtime.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <ServiceManagement/ServiceManagement.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#import <Vision/Vision.h>

typedef struct {
    uint32_t id;
    double x, y, width, height;
    double workX, workY, workWidth, workHeight;
} ZheyeScreen;

bool zheye_cursor_screen(ZheyeScreen *result) {
    @autoreleasepool {
        NSArray<NSScreen *> *screens = NSScreen.screens;
        NSScreen *primary = screens.firstObject;
        if (!primary)
            return false;
        NSScreen *screen = primary;
        NSPoint mouse = NSEvent.mouseLocation;
        for (NSScreen *candidate in screens) {
            if (NSMouseInRect(mouse, candidate.frame, NO)) {
                screen = candidate;
                break;
            }
        }
        const NSRect frame = screen.frame;
        const NSRect work = screen.visibleFrame;
        const double top = NSMaxY(primary.frame);
        *result = (ZheyeScreen){[screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue],
                                frame.origin.x,
                                top - NSMaxY(frame),
                                frame.size.width,
                                frame.size.height,
                                work.origin.x,
                                top - NSMaxY(work),
                                work.size.width,
                                work.size.height};
        return result->id != 0;
    }
}

bool zheye_request_capture_access(void) {
    return CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess();
}

void zheye_history_time(int64_t seconds, char *output, size_t count) {
    const time_t copied = seconds;
    const time_t now = time(NULL);
    struct tm date, today;
    if (!localtime_r(&copied, &date) || !localtime_r(&now, &today))
        return;
    const bool sameDay = date.tm_yday == today.tm_yday && date.tm_year == today.tm_year;
    strftime(output, count, sameDay ? "%H:%M" : "%m/%d %H:%M", &date);
}

void zheye_filename_parts(int64_t seconds, char *output, size_t count) {
    const time_t value = seconds;
    struct tm date;
    if (!localtime_r(&value, &date))
        return;
    strftime(output, count, "%Y-%m-%d-%H-%M-%S", &date);
}

@implementation ZOCRBlock
@end

bool zheye_post_event_access(void) {
    return CGPreflightPostEventAccess();
}

void zheye_request_post_event_access(void) {
    CGRequestPostEventAccess();
}

static NSRunningApplication *zheyePreviousApp = nil;

void zheye_remember_previous_app(void) {
    NSRunningApplication *front = NSWorkspace.sharedWorkspace.frontmostApplication;
    if (front && front.processIdentifier != NSProcessInfo.processInfo.processIdentifier) {
        zheyePreviousApp = front;
    }
}

void zheye_paste_to_previous(void) {
    static BOOL prompted = NO;
    if (!CGPreflightPostEventAccess()) {
        if (!prompted) {
            prompted = YES;
            CGRequestPostEventAccess();
            NSURL *url = [NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"];
            if (url) {
                [NSWorkspace.sharedWorkspace openURL:url];
            }
        }
        return;
    }
    NSRunningApplication *target = zheyePreviousApp;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (target && !target.terminated) {
            [target activateWithOptions:NSApplicationActivateIgnoringOtherApps];
        }
    });
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(140 * NSEC_PER_MSEC)),
                   dispatch_get_main_queue(), ^{
                       CGEventSourceRef src = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
                       CGEventRef down = CGEventCreateKeyboardEvent(src, (CGKeyCode)9, true); // V
                       CGEventRef up = CGEventCreateKeyboardEvent(src, (CGKeyCode)9, false);
                       if (down && up) {
                           CGEventSetFlags(down, kCGEventFlagMaskCommand);
                           CGEventSetFlags(up, kCGEventFlagMaskCommand);
                           CGEventPost(kCGHIDEventTap, down);
                           CGEventPost(kCGHIDEventTap, up);
                       }
                       if (down) CFRelease(down);
                       if (up) CFRelease(up);
                       if (src) CFRelease(src);
                   });
}

void zheye_warmup_ocr(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            @autoreleasepool {
                // Draw real CJK + Latin text so Vision actually warms up its full
                // recognition graph rather than short-circuiting on a blank square.
                NSInteger w = 256, h = 64;
                NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                                pixelsWide:w
                                                                                pixelsHigh:h
                                                                             bitsPerSample:8
                                                                           samplesPerPixel:4
                                                                                  hasAlpha:YES
                                                                                  isPlanar:NO
                                                                            colorSpaceName:NSDeviceRGBColorSpace
                                                                               bytesPerRow:0
                                                                              bitsPerPixel:0];
                if (!rep) return;
                [NSGraphicsContext saveGraphicsState];
                NSGraphicsContext *gc = [NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
                CGContextRef ctx = gc.CGContext;
                CGContextTranslateCTM(ctx, 0, h);
                CGContextScaleCTM(ctx, 1, -1);
                NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:ctx flipped:YES];
                [NSColor.whiteColor setFill];
                NSRectFill(NSMakeRect(0, 0, w, h));
                [@"折页 Aa 123" drawAtPoint:NSMakePoint(16, 16)
                             withAttributes:@{
                                 NSFontAttributeName : [NSFont systemFontOfSize:28 weight:NSFontWeightRegular],
                                 NSForegroundColorAttributeName : NSColor.blackColor
                             }];
                [NSGraphicsContext restoreGraphicsState];
                CGImageRef img = rep.CGImage;
                if (!img) return;
                (void)ZRecognizeBlocks(img);
            }
        });
    });
}

NSArray<ZOCRBlock *> *ZRecognizeBlocks(CGImageRef image) {
    if (!image)
        return @[];
    double w = CGImageGetWidth(image), h = CGImageGetHeight(image);
    if (w < 1 || h < 1)
        return @[];
    VNRecognizeTextRequest *req = [VNRecognizeTextRequest new];
    req.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
    req.recognitionLanguages = @[ @"zh-Hans", @"en-US" ];
    req.usesLanguageCorrection = YES;
    VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
    NSError *error = nil;
    if (![handler performRequests:@[ req ] error:&error] || !req.results.count)
        return @[];
    NSMutableArray<ZOCRBlock *> *rawBlocks = [NSMutableArray array];
    for (VNRecognizedTextObservation *obs in req.results) {
        VNRecognizedText *top = [obs topCandidates:1].firstObject;
        NSString *str = top.string;
        if (!str.length)
            continue;
        CGRect nb = obs.boundingBox; // Normalized, bottom-left origin
        CGFloat lx = nb.origin.x * w;
        CGFloat ly = (1.0 - nb.origin.y - nb.size.height) * h;
        CGFloat lw = nb.size.width * w;
        CGFloat lh = nb.size.height * h;
        NSRect lineRect = NSMakeRect(lx, ly, lw, lh);

        // Extract composed character sequences and compute exact monotonic per-character boxes across
        // Vision's lineRect using CoreText (CTLineGetOffsetForStringIndex), avoiding Vision's post-language-
        // correction range shift on mixed CJK + Latin lines.
        NSMutableArray<NSValue *> *ranges = [NSMutableArray array];
        [str enumerateSubstringsInRange:NSMakeRange(0, str.length)
                                options:NSStringEnumerationByComposedCharacterSequences
                             usingBlock:^(NSString *sub, NSRange subRange, NSRange enclosing, BOOL *stop) {
                                 (void)sub;
                                 (void)enclosing;
                                 (void)stop;
                                 [ranges addObject:[NSValue valueWithRange:subRange]];
                             }];
        NSUInteger count = ranges.count;
        NSMutableArray<NSValue *> *cRects = [NSMutableArray arrayWithCapacity:count];
        static NSDictionary *ctAttrs = nil;
        static dispatch_once_t ctOnce;
        dispatch_once(&ctOnce, ^{
            ctAttrs = @{NSFontAttributeName : [NSFont systemFontOfSize:24 weight:NSFontWeightRegular]};
        });
        NSAttributedString *attrStr = [[NSAttributedString alloc] initWithString:str attributes:ctAttrs];
        CTLineRef ctLine = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)attrStr);
        double typoTotal = ctLine ? CTLineGetTypographicBounds(ctLine, NULL, NULL, NULL) : 0;
        for (NSUInteger i = 0; i < count; i++) {
            NSRange rg = ranges[i].rangeValue;
            CGFloat cx, cw;
            if (ctLine && typoTotal > 0.5) {
                CGFloat o0 = CTLineGetOffsetForStringIndex(ctLine, rg.location, NULL);
                CGFloat o1 = CTLineGetOffsetForStringIndex(ctLine, NSMaxRange(rg), NULL);
                double f0 = MAX(0.0, MIN(1.0, o0 / typoTotal));
                double f1 = MAX(f0, MIN(1.0, o1 / typoTotal));
                cx = lx + lw * f0;
                cw = MAX(1.0, lw * (f1 - f0));
            } else {
                cx = lx + lw * ((double)i / MAX((NSUInteger)1, count));
                cw = MAX(1.0, lw / MAX((NSUInteger)1, count));
            }
            [cRects addObject:[NSValue valueWithRect:NSMakeRect(cx, ly, cw, lh)]];
        }
        if (ctLine)
            CFRelease(ctLine);

        ZOCRBlock *block = [ZOCRBlock new];
        block.rect = lineRect;
        block.text = str;
        block.charRanges = ranges;
        block.charRects = cRects;
        block.selectedChars = [NSIndexSet indexSet];
        [rawBlocks addObject:block];
    }
    // Sort blocks in natural reading order: top-to-bottom, then left-to-right on same line baseline.
    [rawBlocks sortUsingComparator:^NSComparisonResult(ZOCRBlock *a, ZOCRBlock *b) {
        CGFloat ay = NSMidY(a.rect), by = NSMidY(b.rect);
        CGFloat avgH = (a.rect.size.height + b.rect.size.height) * 0.5;
        if (fabs(ay - by) < avgH * 0.45) {
            if (a.rect.origin.x < b.rect.origin.x) return NSOrderedAscending;
            if (a.rect.origin.x > b.rect.origin.x) return NSOrderedDescending;
            return NSOrderedSame;
        }
        return ay < by ? NSOrderedAscending : NSOrderedDescending;
    }];
    return rawBlocks;
}

NSString *ZRecognizeText(CGImageRef image) {
    NSArray<ZOCRBlock *> *blocks = ZRecognizeBlocks(image);
    if (!blocks.count)
        return nil;
    NSMutableArray<NSString *> *lines = [NSMutableArray arrayWithCapacity:blocks.count];
    for (ZOCRBlock *b in blocks)
        [lines addObject:b.text];
    return [lines componentsJoinedByString:@"\n"];
}

bool zheye_resolve_file_url(const char *input, char *output, size_t capacity) {
    if (!input || !output || !capacity)
        return false;
    @autoreleasepool {
        NSString *str = [NSString stringWithUTF8String:input];
        if (!str.length)
            return false;
        NSURL *url = [NSURL URLWithString:str];
        if (!url)
            return false;
        NSURL *resolved = url.filePathURL ?: url;
        NSString *abs = resolved.absoluteString;
        if (!abs.length)
            return false;
        const char *utf8 = abs.UTF8String;
        if (!utf8)
            return false;
        size_t len = strlen(utf8);
        if (len + 1 > capacity)
            return false;
        memcpy(output, utf8, len + 1);
        return true;
    }
}

static NSString *launchAgentPath(void) {
    return [NSHomeDirectory() stringByAppendingPathComponent:@"Library/LaunchAgents/io.zheye.desktop.plist"];
}

uint32_t zheye_launch_at_login_status(void) {
    if ([NSFileManager.defaultManager fileExistsAtPath:launchAgentPath()])
        return 1;
    if (![NSBundle.mainBundle.bundleURL.pathExtension.lowercaseString isEqualToString:@"app"])
        return 3;
    if (@available(macOS 13.0, *)) {
        switch (SMAppService.mainAppService.status) {
        case SMAppServiceStatusEnabled:
            return 1;
        case SMAppServiceStatusRequiresApproval:
            return 2;
        case SMAppServiceStatusNotRegistered:
            return 0;
        default:
            return 0;
        }
    }
    return 0;
}

bool zheye_set_launch_at_login(bool enabled) {
    NSString *plistPath = launchAgentPath();
    if (!enabled) {
        if (@available(macOS 13.0, *)) {
            NSError *error = nil;
            [SMAppService.mainAppService unregisterAndReturnError:&error];
        }
        if ([NSFileManager.defaultManager fileExistsAtPath:plistPath]) {
            NSError *rmErr = nil;
            return [NSFileManager.defaultManager removeItemAtPath:plistPath error:&rmErr] == YES;
        }
        return true;
    }
    if ([NSBundle.mainBundle.bundleURL.pathExtension.lowercaseString isEqualToString:@"app"]) {
        if (@available(macOS 13.0, *)) {
            NSError *error = nil;
            if ([SMAppService.mainAppService registerAndReturnError:&error] &&
                SMAppService.mainAppService.status == SMAppServiceStatusEnabled) {
                [NSFileManager.defaultManager removeItemAtPath:plistPath error:nil];
                return true;
            }
        }
    }
    NSString *exe = NSBundle.mainBundle.executablePath;
    if (!exe.length)
        return false;
    NSString *dir = [plistPath stringByDeletingLastPathComponent];
    [NSFileManager.defaultManager createDirectoryAtPath:dir
                            withIntermediateDirectories:YES
                                             attributes:nil
                                                  error:nil];
    NSDictionary *dict = @{
        @"Label" : @"io.zheye.desktop",
        @"ProgramArguments" : @[ exe ],
        @"RunAtLoad" : @YES,
        @"ProcessType" : @"Interactive",
    };
    return [dict writeToFile:plistPath atomically:YES] == YES;
}

void zheye_activate_app(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [NSApp activateIgnoringOtherApps:YES];
    });
}

void zheye_set_dock_icon(bool show) {
    dispatch_async(dispatch_get_main_queue(), ^{
        NSApplicationActivationPolicy policy =
            show ? NSApplicationActivationPolicyRegular : NSApplicationActivationPolicyAccessory;
        if (NSApp.activationPolicy != policy) {
            [NSApp setActivationPolicy:policy];
            if (show)
                [NSApp activateIgnoringOtherApps:NO];
        }
    });
}

@interface ZheyeMenuTarget : NSObject
+ (instancetype)shared;
- (void)openPreferences:(id)sender;
@end

@implementation ZheyeMenuTarget
+ (instancetype)shared {
    static ZheyeMenuTarget *instance;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        instance = [ZheyeMenuTarget new];
    });
    return instance;
}
- (void)openPreferences:(id)sender {
    (void)sender;
    ZSend(ZSettings, 0, nil);
}
@end

static BOOL zheye_reopen_handler(id self, SEL _cmd, NSApplication *sender, BOOL hasVisible) {
    (void)self;
    (void)_cmd;
    (void)sender;
    (void)hasVisible;
    ZSend(ZSettings, 0, nil);
    return YES;
}

void zheye_install_app_menu(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        static dispatch_once_t once;
        dispatch_once(&once, ^{
            id delegate = NSApp.delegate;
            if (delegate) {
                SEL sel = @selector(applicationShouldHandleReopen:hasVisibleWindows:);
                class_replaceMethod([delegate class], sel, (IMP)zheye_reopen_handler, "B@:@B");
            }
            NSMenu *mainMenu = [[NSMenu alloc] initWithTitle:@"MainMenu"];

            // App menu
            NSMenuItem *appItem = [NSMenuItem new];
            NSMenu *appMenu = [[NSMenu alloc] initWithTitle:@"折页"];
            [appMenu addItemWithTitle:@"关于折页"
                               action:@selector(orderFrontStandardAboutPanel:)
                        keyEquivalent:@""];
            [appMenu addItem:NSMenuItem.separatorItem];
            NSMenuItem *prefs = [[NSMenuItem alloc] initWithTitle:@"偏好设置…"
                                                           action:@selector(openPreferences:)
                                                    keyEquivalent:@","];
            prefs.target = ZheyeMenuTarget.shared;
            [appMenu addItem:prefs];
            [appMenu addItem:NSMenuItem.separatorItem];
            [appMenu addItemWithTitle:@"隐藏折页" action:@selector(hide:) keyEquivalent:@"h"];
            NSMenuItem *hideOthers = [appMenu addItemWithTitle:@"隐藏其他"
                                                        action:@selector(hideOtherApplications:)
                                                 keyEquivalent:@"h"];
            hideOthers.keyEquivalentModifierMask = NSEventModifierFlagOption | NSEventModifierFlagCommand;
            [appMenu addItemWithTitle:@"显示全部"
                               action:@selector(unhideAllApplications:)
                        keyEquivalent:@""];
            [appMenu addItem:NSMenuItem.separatorItem];
            [appMenu addItemWithTitle:@"退出折页" action:@selector(terminate:) keyEquivalent:@"q"];
            appItem.submenu = appMenu;
            [mainMenu addItem:appItem];

            // Edit menu (enables native Cmd+Z/X/C/V/A in text fields)
            NSMenuItem *editItem = [NSMenuItem new];
            NSMenu *editMenu = [[NSMenu alloc] initWithTitle:@"编辑"];
            [editMenu addItemWithTitle:@"撤销" action:@selector(undo:) keyEquivalent:@"z"];
            NSMenuItem *redo = [editMenu addItemWithTitle:@"重做"
                                                   action:@selector(redo:)
                                            keyEquivalent:@"Z"];
            redo.keyEquivalentModifierMask = NSEventModifierFlagShift | NSEventModifierFlagCommand;
            [editMenu addItem:NSMenuItem.separatorItem];
            [editMenu addItemWithTitle:@"剪切" action:@selector(cut:) keyEquivalent:@"x"];
            [editMenu addItemWithTitle:@"拷贝" action:@selector(copy:) keyEquivalent:@"c"];
            [editMenu addItemWithTitle:@"粘贴" action:@selector(paste:) keyEquivalent:@"v"];
            [editMenu addItemWithTitle:@"全选" action:@selector(selectAll:) keyEquivalent:@"a"];
            editItem.submenu = editMenu;
            [mainMenu addItem:editItem];

            NSApp.mainMenu = mainMenu;
        });
    });
}
// Cache only a filter, never a frame or a running capture. Excluding the whole
// process also excludes pins and preview windows created after the first shot.
static SCContentFilter *lastFilter;
static CGDirectDisplayID lastID;
static NSInteger generation;
void ZFilter(CGDirectDisplayID displayID, void (^done)(SCContentFilter *)) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        [NSNotificationCenter.defaultCenter
            addObserverForName:NSApplicationDidChangeScreenParametersNotification
                        object:nil
                         queue:NSOperationQueue.mainQueue
                    usingBlock:^(NSNotification *n) {
                        (void)n;
                        lastFilter = nil;
                    }];
    });
    if (lastID == displayID && lastFilter) {
        done(lastFilter);
        return;
    }
    [SCShareableContent
        getShareableContentExcludingDesktopWindows:NO
                               onScreenWindowsOnly:YES
                                 completionHandler:^(SCShareableContent *content, NSError *error) {
                                     (void)error;
                                     SCDisplay *display = nil;
                                     for (SCDisplay *d in content.displays)
                                         if (d.displayID == displayID)
                                             display = d;
                                     SCContentFilter *filter =
                                         display ? [[SCContentFilter alloc] initWithDisplay:display
                                                                      excludingApplications:@[]
                                                                           exceptingWindows:@[]]
                                                 : nil;
                                     dispatch_async(dispatch_get_main_queue(), ^{
                                         lastFilter = filter;
                                         lastID = displayID;
                                         done(filter);
                                     });
                                 }];
}
extern void zheye_dismiss_capture(void);
extern bool zheye_has_open_capture(void);
void zheye_capture_display(CGDirectDisplayID displayID) {
    NSInteger token = ++generation;
    CFTimeInterval start = CACurrentMediaTime();
    BOOL hadCapture = zheye_has_open_capture();
    zheye_dismiss_capture();
    void (^runCapture)(void) = ^{
        if (token != generation)
            return;
        // Snapshot WindowServer order once, in parallel with the image.
        pid_t frontPID = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        __block NSArray *windows;
        __block __weak ZPanel *shot;
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
            NSArray *info = CFBridgingRelease(CGWindowListCopyWindowInfo(
                kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
            dispatch_async(dispatch_get_main_queue(), ^{
                if (token != generation)
                    return;
                if (shot)
                    [shot recommendWindows:info frontPID:frontPID];
                else
                    windows = info;
            });
        });
        ZFilter(displayID, ^(SCContentFilter *filter) {
            if (token != generation)
                return;
            if (!filter) {
                ZFail(@"无法获取显示器，请检查录屏权限。");
                return;
            }
            SCStreamConfiguration *config = [SCStreamConfiguration new];
            config.width = llround(filter.contentRect.size.width * filter.pointPixelScale);
            config.height = llround(filter.contentRect.size.height * filter.pointPixelScale);
            config.showsCursor = NO;
            [SCScreenshotManager
                captureImageWithFilter:filter
                         configuration:config
                     completionHandler:^(CGImageRef image, NSError *error) {
                         (void)error;
                         CGImageRef retained = image ? CGImageRetain(image) : NULL;
                         dispatch_async(dispatch_get_main_queue(), ^{
                             if (token == generation) {
                                 NSScreen *screen = nil;
                                 for (NSScreen *s in NSScreen.screens)
                                     if ([s.deviceDescription[@"NSScreenNumber"] unsignedIntValue] == displayID)
                                         screen = s;
                                 if (retained && screen) {
                                     shot = ZOpenImage(retained, ZScreen, screen);
                                     if (windows)
                                         [shot recommendWindows:windows frontPID:frontPID];
                                     if (getenv("ZHEYE_TIMING"))
                                         fprintf(stderr, "screen request -> panel %.1f ms\n",
                                                 (CACurrentMediaTime() - start) * 1000);
                                 } else {
                                     lastFilter = nil;
                                     ZFail(@"截图失败，请检查屏幕录制权限或重新选择显示器。");
                                 }
                             }
                             if (retained)
                                 CGImageRelease(retained);
                         });
                     }];
        });
    };
    if (hadCapture) {
        // Give WindowServer a moment to tear down the previous overlay so it isn't captured white.
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(80 * NSEC_PER_MSEC)),
                       dispatch_get_main_queue(), runCapture);
    } else {
        runCapture();
    }
}

void ZOutput(CGImageRef image, ZMessage message) {
    CGImageRetain(image);
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        NSMutableData *bytes = [NSMutableData data];
        CGImageDestinationRef dst = CGImageDestinationCreateWithData(
            (__bridge CFMutableDataRef)bytes, (__bridge CFStringRef)UTTypePNG.identifier, 1, NULL);
        if (dst)
            CGImageDestinationAddImage(dst, image, NULL);
        if (dst && CGImageDestinationFinalize(dst))
            ZSend(message, 0, bytes);
        else
            ZFail(@"图片编码失败");
        if (dst)
            CFRelease(dst);
        CGImageRelease(image);
    });
}

// Resolve bundle identifiers as well as legacy entries saved by localized name.
bool zheye_source_icon(const char *name, uint8_t *rgba) {
    @autoreleasepool {
        NSString *key = [NSString stringWithUTF8String:name];
        NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
        NSURL *url = [workspace URLForApplicationWithBundleIdentifier:key];
        if (!url && [key isEqual:@"折页"])
            url = NSBundle.mainBundle.bundleURL;
        if (!url)
            for (NSRunningApplication *app in workspace.runningApplications) {
                if ([app.localizedName isEqual:key]) {
                    url = app.bundleURL;
                    break;
                }
            }
        if (!url && [key isEqual:key.lastPathComponent]) {
            for (NSString *dir in
                 @[ @"/Applications", @"/System/Applications", @"/System/Applications/Utilities" ]) {
                NSString *path =
                    [dir stringByAppendingPathComponent:[key stringByAppendingPathExtension:@"app"]];
                if ([NSFileManager.defaultManager fileExistsAtPath:path]) {
                    url = [NSURL fileURLWithPath:path];
                    break;
                }
            }
        }
        if (!url)
            return false;
        NSImage *icon = [workspace iconForFile:url.path];
        NSRect box = NSMakeRect(0, 0, 48, 48);
        CGImageRef image = [icon CGImageForProposedRect:&box context:nil hints:nil];
        if (!image)
            return false;
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef c =
            CGBitmapContextCreate(rgba, 48, 48, 8, 48 * 4, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(space);
        if (!c)
            return false;
        CGContextDrawImage(c, CGRectMake(0, 0, 48, 48), image);
        CGContextRelease(c);
        return true;
    }
}
