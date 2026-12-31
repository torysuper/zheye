#import "ui.h"
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

static ZCallback callback;
static BOOL saveCapture;
static NSMutableDictionary<NSNumber *, ZPanel *> *pins;
static uint64_t nextPinID = 1;

void zheye_set_ui_callback(ZCallback handler) { callback = handler; }
void ZSend(ZMessage event, uint64_t key, NSData *data) {
    if (callback)
        callback(event, key, data.bytes, data.length);
}
void ZFail(NSString *error) { ZSend(ZFailure, 0, [error dataUsingEncoding:NSUTF8StringEncoding]); }

void zheye_choose_path(uint32_t kind, const char *directory, const char *filename) {
    NSString *folder =
        directory ? [[NSFileManager defaultManager] stringWithFileSystemRepresentation:directory
                                                                                length:strlen(directory)]
                  : nil;
    NSString *defaultName =
        filename && filename[0] ? [NSString stringWithUTF8String:filename] : nil;
    dispatch_async(dispatch_get_main_queue(), ^{
        [NSApp activateIgnoringOtherApps:YES];
        NSSavePanel *dialog;
        if (kind == 2) {
            NSOpenPanel *chooser = [NSOpenPanel openPanel];
            chooser.canChooseFiles = NO;
            chooser.canChooseDirectories = YES;
            chooser.canCreateDirectories = YES;
            chooser.prompt = @"选取";
            dialog = chooser;
        } else if (kind == 3) {
            dialog = [NSSavePanel savePanel];
            dialog.allowedContentTypes = @[ UTTypeJSON ];
            dialog.nameFieldStringValue = defaultName.length ? defaultName : @"折页配置.json";
            dialog.canCreateDirectories = YES;
            dialog.extensionHidden = NO;
        } else if (kind == 4) {
            NSOpenPanel *chooser = [NSOpenPanel openPanel];
            chooser.canChooseFiles = YES;
            chooser.canChooseDirectories = NO;
            chooser.allowedContentTypes = @[ UTTypeJSON ];
            chooser.prompt = @"导入";
            dialog = chooser;
        } else {
            dialog = [NSSavePanel savePanel];
            dialog.allowedContentTypes = @[ kind == 1 ? UTTypeJPEG : UTTypePNG ];
            dialog.nameFieldStringValue =
                defaultName.length ? defaultName
                                   : [@"折页截图." stringByAppendingString:kind == 1 ? @"jpg" : @"png"];
            dialog.canCreateDirectories = YES;
            dialog.extensionHidden = NO;
        }
        if (folder.length)
            dialog.directoryURL = [NSURL fileURLWithPath:folder isDirectory:YES];
        dialog.level = NSStatusWindowLevel + 1;
        [dialog beginWithCompletionHandler:^(NSModalResponse response) {
            const char *name = response == NSModalResponseOK ? dialog.URL.fileSystemRepresentation : NULL;
            ZMessage msg = kind == 2 ? ZDirectory
                         : kind == 3 ? ZConfigExport
                         : kind == 4 ? ZConfigImport
                                     : ZExportPath;
            ZSend(msg, 0,
                  name ? [NSData dataWithBytes:name length:strlen(name)] : nil);
        }];
    });
}
static uint32_t appAppearance;
static uint32_t appScheme;
static BOOL pinsHidden;
bool zheye_system_is_dark(void) {
    CFPropertyListRef style =
        CFPreferencesCopyAppValue(CFSTR("AppleInterfaceStyle"), kCFPreferencesAnyApplication);
    bool dark = false;
    if (style) {
        if (CFGetTypeID(style) == CFStringGetTypeID())
            dark = CFStringCompare((CFStringRef)style, CFSTR("Dark"), kCFCompareCaseInsensitive) ==
                   kCFCompareEqualTo;
        CFRelease(style);
    }
    return dark;
}
static BOOL isDark(void) {
    if (appAppearance == 2)
        return YES;
    if (appAppearance == 1)
        return NO;
    return zheye_system_is_dark();
}
NSAppearance *ZAppearance(void) {
    if (appAppearance == 1)
        return [NSAppearance appearanceNamed:NSAppearanceNameAqua];
    if (appAppearance == 2)
        return [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    return nil;
}
static NSColor *dynamicColor(NSColor * (^block)(BOOL dark)) {
    return [NSColor colorWithName:nil
                  dynamicProvider:^NSColor *(NSAppearance *appearance) {
                      NSAppearanceName best = [appearance
                          bestMatchFromAppearancesWithNames:@[ NSAppearanceNameAqua, NSAppearanceNameDarkAqua ]];
                      return block([best isEqualToString:NSAppearanceNameDarkAqua]);
                  }];
}
NSColor *ZAccent(void) {
    return dynamicColor(^NSColor *(BOOL dark) {
        if (appScheme == 1)
            return dark ? [NSColor colorWithSRGBRed:.949 green:.949 blue:.969 alpha:1]
                        : [NSColor colorWithSRGBRed:.114 green:.114 blue:.122 alpha:1];
        if (appScheme == 2)
            return dark ? [NSColor colorWithSRGBRed:.416 green:.631 blue:.80 alpha:1]
                        : [NSColor colorWithSRGBRed:.169 green:.357 blue:.518 alpha:1];
        return dark ? [NSColor colorWithSRGBRed:.039 green:.518 blue:1 alpha:1]
                    : [NSColor colorWithSRGBRed:0 green:.478 blue:1 alpha:1];
    });
}
NSColor *ZInk(void) {
    return dynamicColor(^NSColor *(BOOL dark) {
        if (appScheme == 2)
            return dark ? [NSColor colorWithSRGBRed:.937 green:.925 blue:.902 alpha:1]
                        : [NSColor colorWithSRGBRed:.157 green:.149 blue:.137 alpha:1];
        return dark ? [NSColor colorWithSRGBRed:.96 green:.96 blue:.97 alpha:1]
                    : [NSColor colorWithSRGBRed:.114 green:.114 blue:.122 alpha:1];
    });
}
NSColor *ZPlateColor(void) {
    return dynamicColor(^NSColor *(BOOL dark) {
        if (appScheme == 1)
            return dark ? [NSColor colorWithSRGBRed:.133 green:.133 blue:.145 alpha:.98]
                        : [NSColor colorWithSRGBRed:1 green:1 blue:1 alpha:.99];
        if (appScheme == 2)
            return dark ? [NSColor colorWithSRGBRed:.153 green:.149 blue:.137 alpha:.98]
                        : [NSColor colorWithSRGBRed:1 green:.996 blue:.988 alpha:.99];
        return dark ? [NSColor colorWithSRGBRed:.165 green:.165 blue:.173 alpha:.98]
                    : [NSColor colorWithSRGBRed:1 green:1 blue:1 alpha:.99];
    });
}
NSColor *ZSelected(void) {
    return dynamicColor(^NSColor *(BOOL dark) {
        if (appScheme == 1)
            return dark ? [NSColor colorWithSRGBRed:.196 green:.196 blue:.22 alpha:1]
                        : [NSColor colorWithSRGBRed:.929 green:.929 blue:.941 alpha:1];
        if (appScheme == 2)
            return dark ? [NSColor colorWithSRGBRed:.173 green:.227 blue:.282 alpha:1]
                        : [NSColor colorWithSRGBRed:.894 green:.922 blue:.949 alpha:1];
        return dark ? [NSColor colorWithSRGBRed:.11 green:.204 blue:.322 alpha:1]
                    : [NSColor colorWithSRGBRed:.902 green:.945 blue:1 alpha:1];
    });
}
NSColor *ZBorder(void) {
    return dynamicColor(^NSColor *(BOOL dark) {
        if (appScheme == 1)
            return dark ? [NSColor colorWithSRGBRed:.196 green:.196 blue:.212 alpha:1]
                        : [NSColor colorWithSRGBRed:.918 green:.918 blue:.918 alpha:1];
        if (appScheme == 2)
            return dark ? [NSColor colorWithSRGBRed:.22 green:.212 blue:.196 alpha:1]
                        : [NSColor colorWithSRGBRed:.902 green:.894 blue:.871 alpha:1];
        return dark ? [NSColor colorWithSRGBRed:.227 green:.227 blue:.235 alpha:1]
                    : [NSColor colorWithSRGBRed:.898 green:.898 blue:.918 alpha:1];
    });
}
static void refreshAppearance(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        NSAppearance *appearance = ZAppearance();
        NSApp.appearance = appearance;
        for (ZPanel *p in pins.allValues) {
            p.appearance = appearance;
            if (p.bar) {
                p.bar.appearance = appearance;
                p.bar.contentView.layer.backgroundColor = ZPlateColor().CGColor;
                p.bar.contentView.layer.borderColor = ZBorder().CGColor;
            }
            if (p.mode != ZFile)
                [p updateBar];
            [p.contentView setNeedsDisplay:YES];
        }
    });
}
static NSColor *selected(void) { return ZSelected(); }
static NSColor *line(void) { return ZBorder(); }
void zheye_set_appearance(uint32_t mode) {
    appAppearance = mode > 2 ? 0 : mode;
    refreshAppearance();
}
void zheye_set_color_theme(uint32_t scheme) {
    appScheme = scheme > 2 ? 0 : scheme;
    refreshAppearance();
}
void zheye_toggle_pins_visible(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        BOOL anyVisible = NO;
        for (ZPanel *p in pins.allValues) {
            if (p.mode != ZScreen && p.isVisible) {
                anyVisible = YES;
                break;
            }
        }
        pinsHidden = anyVisible;
        for (ZPanel *p in pins.allValues) {
            if (p.mode == ZScreen)
                continue;
            if (pinsHidden) {
                [p.bar orderOut:nil];
                [p orderOut:nil];
            } else {
                [p orderFrontRegardless];
            }
        }
    });
}
static const NSUInteger borderless = NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel;

@interface ZBar : NSPanel
@end
@implementation ZBar
- (BOOL)canBecomeKeyWindow {
    return NO;
}
@end
@interface ZBarButton : NSButton {
    NSTrackingArea *_track;
    CGColorRef _savedBg;
    BOOL _hovering;
}
@end
@implementation ZBarButton
- (BOOL)acceptsFirstMouse:(NSEvent *)e {
    return YES;
}
- (void)resetCursorRects {
    [self addCursorRect:self.bounds cursor:NSCursor.pointingHandCursor];
}
- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (_track)
        [self removeTrackingArea:_track];
    _track = [[NSTrackingArea alloc] initWithRect:self.bounds
                                          options:NSTrackingMouseEnteredAndExited | NSTrackingActiveAlways |
                                                  NSTrackingInVisibleRect
                                            owner:self
                                         userInfo:nil];
    [self addTrackingArea:_track];
}
- (void)animateScale:(CGFloat)to duration:(CFTimeInterval)dur {
    if (!self.layer)
        return;
    CGRect b = self.layer.bounds;
    if (CGRectIsEmpty(b))
        return;
    self.layer.anchorPoint = CGPointMake(0.5, 0.5);
    self.layer.position = CGPointMake(NSMidX(self.frame), NSMidY(self.frame));
    CABasicAnimation *anim = [CABasicAnimation animationWithKeyPath:@"transform.scale"];
    anim.toValue = @(to);
    anim.duration = dur;
    anim.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseOut];
    anim.removedOnCompletion = NO;
    anim.fillMode = kCAFillModeForwards;
    [self.layer addAnimation:anim forKey:@"hover-scale"];
}
- (void)mouseEntered:(NSEvent *)event {
    (void)event;
    if (!self.isEnabled)
        return;
    _hovering = YES;
    _savedBg = self.layer.backgroundColor ? CGColorRetain(self.layer.backgroundColor) : NULL;
    if (!_savedBg || CGColorGetAlpha(_savedBg) < 0.05) {
        self.layer.backgroundColor = [NSColor colorWithWhite:0.5 alpha:0.13].CGColor;
    }
    [self animateScale:1.07 duration:0.12];
}
- (void)mouseExited:(NSEvent *)event {
    (void)event;
    _hovering = NO;
    if (_savedBg) {
        self.layer.backgroundColor = _savedBg;
        CGColorRelease(_savedBg);
        _savedBg = NULL;
    } else {
        self.layer.backgroundColor = nil;
    }
    [self animateScale:1.0 duration:0.12];
}
- (void)setHighlighted:(BOOL)highlighted {
    [super setHighlighted:highlighted];
    self.alphaValue = highlighted ? 0.68 : 1.0;
    [self animateScale:highlighted ? 0.93 : (_hovering ? 1.07 : 1.0) duration:0.08];
}
- (void)dealloc {
    if (_savedBg)
        CGColorRelease(_savedBg);
}
@end

NSPanel *ZPlate(NSSize size) {
    NSPanel *panel = [[ZBar alloc] initWithContentRect:(NSRect){NSZeroPoint, size}
                                             styleMask:borderless
                                               backing:NSBackingStoreBuffered
                                                 defer:NO];
    panel.backgroundColor = NSColor.clearColor;
    panel.opaque = NO;
    panel.releasedWhenClosed = NO;
    panel.hasShadow = YES;
    panel.hidesOnDeactivate = NO;
    panel.level = NSFloatingWindowLevel;
    panel.animationBehavior = NSWindowAnimationBehaviorNone;
    panel.appearance = ZAppearance();
    NSView *view = panel.contentView;
    view.wantsLayer = YES;
    NSColor *bg = isDark() ? [NSColor colorWithSRGBRed:.149 green:.165 blue:.18 alpha:.98]
                           : [NSColor colorWithSRGBRed:.976 green:.976 blue:.98 alpha:.99];
    NSColor *bd = isDark() ? [NSColor colorWithSRGBRed:.224 green:.251 blue:.275 alpha:1]
                           : [NSColor colorWithSRGBRed:.82 green:.83 blue:.85 alpha:1];
    view.layer.backgroundColor = bg.CGColor;
    view.layer.cornerRadius = 10;
    view.layer.borderWidth = 1;
    view.layer.borderColor = bd.CGColor;
    return panel;
}

NSButton *ZButton(NSView *view, CGFloat x, NSString *symbol, NSString *tip, id target, SEL action) {
    NSButton *b = [[ZBarButton alloc] initWithFrame:NSMakeRect(x, view.bounds.size.height - 36, 30, 30)];
    NSImage *image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:tip];
    b.image = [image imageWithSymbolConfiguration:[NSImageSymbolConfiguration
                                                      configurationWithPointSize:14
                                                                          weight:NSFontWeightMedium]];
    b.bordered = NO;
    b.contentTintColor = ZInk();
    b.imageScaling = NSImageScaleNone;
    b.toolTip = tip;
    b.target = target;
    b.action = action;
    b.wantsLayer = YES;
    b.layer.cornerRadius = 7;
    [view addSubview:b];
    return b;
}

static NSScreen *currentScreen(void) {
    for (NSScreen *s in NSScreen.screens)
        if (NSPointInRect(NSEvent.mouseLocation, s.frame))
            return s;
    return NSScreen.mainScreen;
}

// Try positions adjacent to existing pins before cascading on a full desktop.
static NSRect placementAvoiding(NSRect work, NSSize size, ZPanel *capture) {
    work = NSInsetRect(work, 14, 14);
    NSMutableArray *xs = [NSMutableArray arrayWithObject:@(NSMaxX(work) - size.width)];
    NSMutableArray *ys = [NSMutableArray arrayWithObject:@(NSMaxY(work) - size.height)];
    NSMutableArray<NSValue *> *occupied = [NSMutableArray array];
    if (capture) {
        ZCanvas *v = capture.canvas;
        NSRect crop = [capture convertRectToScreen:[v convertRect:v.displaySelection toView:nil]];
        [occupied addObject:[NSValue valueWithRect:crop]];
        if (capture.bar.isVisible)
            [occupied addObject:[NSValue valueWithRect:capture.bar.frame]];
        [xs addObject:@(NSMinX(work))];
        [ys addObject:@(NSMinY(work))];
    }
    for (ZPanel *p in pins.allValues)
        if (p.isVisible && p.mode != ZScreen)
            [occupied addObject:[NSValue valueWithRect:p.frame]];
    for (NSValue *value in occupied) {
        [xs addObject:@(NSMinX(value.rectValue) - size.width - 10)];
        [ys addObject:@(NSMinY(value.rectValue) - size.height - 10)];
    }
    NSArray *xList = [xs sortedArrayUsingSelector:@selector(compare:)];
    NSArray *yList = [ys sortedArrayUsingSelector:@selector(compare:)];
    NSRect best = NSMakeRect(NSMaxX(work) - size.width, NSMaxY(work) - size.height, size.width, size.height);
    CGFloat least = CGFLOAT_MAX;
    for (NSNumber *y in yList.reverseObjectEnumerator)
        for (NSNumber *x in xList.reverseObjectEnumerator) {
            NSRect r = NSMakeRect(x.doubleValue, y.doubleValue, size.width, size.height);
            if (!NSContainsRect(work, r))
                continue;
            CGFloat cost = 0;
            for (NSValue *value in occupied) {
                NSRect overlap = NSIntersectionRect(r, NSInsetRect(value.rectValue, -6, -6));
                cost += overlap.size.width * overlap.size.height;
            }
            if (!cost)
                return r;
            if (cost < least) {
                least = cost;
                best = r;
            }
        }
    if (capture)
        return best;
    CGFloat d = 18 * (1 + pins.count % 6);
    best.origin.x = MAX(NSMinX(work), best.origin.x - d);
    best.origin.y = MAX(NSMinY(work), best.origin.y - d);
    return best;
}

static NSRect placement(NSRect work, NSSize size) {
    return placementAvoiding(work, size, nil);
}

@interface ZSurface : NSView
@property NSImage *icon;
@end
@implementation ZSurface
- (BOOL)acceptsFirstMouse:(NSEvent *)e {
    return YES;
}
- (BOOL)acceptsFirstResponder {
    return YES;
}
- (void)mouseDown:(NSEvent *)e {
    ZPanel *p = (ZPanel *)self.window;
    [p makeKeyAndOrderFront:nil];
    [p beginDrag:e];
    if (e.clickCount == 2 && p.file) {
        if (![NSWorkspace.sharedWorkspace openURL:p.file])
            ZFail(@"无法打开文件，请检查文件是否已经移动。");
    }
}
- (void)mouseDragged:(NSEvent *)e {
    [(ZPanel *)self.window drag:e];
}
- (void)drawRect:(NSRect)r {
    if (_icon)
        [_icon drawInRect:NSInsetRect(self.bounds, 4, 4)];
    else {
        [(isDark() ? [NSColor colorWithSRGBRed:.21 green:.20 blue:.16 alpha:1]
                   : [NSColor colorWithSRGBRed:1 green:.978 blue:.895 alpha:1]) set];
        NSRectFill(self.bounds);
        [(isDark() ? [NSColor colorWithWhite:1 alpha:.2]
                   : [NSColor colorWithWhite:.3 alpha:.2]) set];
        NSRectFill(NSMakeRect(NSMidX(self.bounds) - 16, self.bounds.size.height - 9, 32, 2));
    }
}
@end

static ZPanel *openImage(CGImageRef image, ZMode mode, NSScreen *screen, NSRect exact);
static void pulse(ZPanel *p) {
    NSView *v = p.canvas;
    v.wantsLayer = YES;
    v.layer.borderColor = [NSColor colorWithSRGBRed:.19 green:.62 blue:.94 alpha:1].CGColor;
    CABasicAnimation *flash = [CABasicAnimation animationWithKeyPath:@"borderWidth"];
    flash.fromValue = @3;
    flash.toValue = @0;
    flash.duration = .56;
    flash.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseOut];
    [v.layer addAnimation:flash forKey:@"pin-location"];
}
@interface ZImageSurface : NSView
@end
@implementation ZImageSurface
- (BOOL)acceptsFirstMouse:(NSEvent *)event {
    return YES;
}
- (void)resetCursorRects {
    [super resetCursorRects];
    if (((ZPanel *)self.window).initialShade)
        [self addCursorRect:self.bounds cursor:NSCursor.crosshairCursor];
}
@end

@implementation ZPanel (Recommendation)
- (void)showSuggestion:(NSRect)r {
    CAShapeLayer *shade = self.initialShade;
    self.suggested = r;
    NSRect bounds = shade.bounds;
    // WindowServer and the canvas use a top-left origin. The surface layer is unflipped.
    NSRect hole = NSMakeRect(r.origin.x, NSHeight(bounds) - NSMaxY(r), NSWidth(r), NSHeight(r));
    NSBezierPath *path = [NSBezierPath bezierPathWithRect:bounds];
    BOOL found = !NSIsEmptyRect(r);
    if (found)
        [path appendBezierPathWithRect:hole];
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    shade.path = path.CGPath;
    CALayer *edge = shade.sublayers.firstObject;
    edge.hidden = !found;
    edge.frame = hole;
    CATextLayer *hint = (CATextLayer *)shade.sublayers.lastObject;
    hint.string = found ? @"单击选中窗口   ·   拖动自由框选" : @"拖动自由框选   ·   Esc 取消";
    CGFloat y = found ? NSMaxY(hole) + 8 : NSHeight(bounds) - 64;
    if (y + 32 > NSHeight(bounds))
        y = NSMinY(hole) > 44 ? NSMinY(hole) - 40 : NSHeight(bounds) - 64;
    CGFloat x = (found ? NSMidX(hole) : NSMidX(bounds)) - 120;
    hint.frame = NSMakeRect(MAX(0, MIN(x, NSWidth(bounds) - 240)), y, 240, 24);
    [CATransaction commit];
}
- (NSRect)windowAt:(NSPoint)point {
    for (NSValue *value in self.windowRects)
        if (NSPointInRect(point, value.rectValue))
            return value.rectValue;
    return NSZeroRect;
}
- (void)recommendWindows:(NSArray<NSDictionary *> *)windows frontPID:(pid_t)pid {
    if (!self.initialShade || self.selectionDown || !self.isVisible)
        return;
    NSRect screen = self.frame;
    screen.origin.y = NSMaxY(NSScreen.screens.firstObject.frame) - NSMaxY(screen);
    NSRect front = NSZeroRect;
    NSMutableArray *rects = [NSMutableArray array];
    for (NSDictionary *info in windows) {
        pid_t owner = [info[(__bridge id)kCGWindowOwnerPID] intValue];
        if (owner == getpid() || owner <= 0 || [info[(__bridge id)kCGWindowLayer] intValue] != 0 ||
            [info[(__bridge id)kCGWindowAlpha] doubleValue] <= .01)
            continue;
        CGRect r;
        NSDictionary *bounds = info[(__bridge id)kCGWindowBounds];
        if (!bounds || !CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)bounds, &r))
            continue;
        r = NSIntersectionRect(screen, r);
        if (NSWidth(r) < 28 || NSHeight(r) < 22)
            continue;
        r = NSOffsetRect(r, -screen.origin.x, -screen.origin.y);
        [rects addObject:[NSValue valueWithRect:r]];
        if (owner == pid && NSIsEmptyRect(front))
            front = r;
    }
    self.windowRects = rects;
    NSPoint cursor = [self.canvas convertPoint:self.mouseLocationOutsideOfEventStream fromView:nil];
    [self showSuggestion:NSIsEmptyRect(front) ? [self windowAt:cursor] : front];
}
- (BOOL)handleRecommendation:(NSEvent *)e {
    ZCanvas *v = self.canvas;
    if (e.type == NSEventTypeMouseMoved && !self.selectionDown) {
        NSRect next = [self windowAt:[v convertPoint:e.locationInWindow fromView:nil]];
        if (!NSEqualRects(next, self.suggested))
            [self showSuggestion:next];
        return YES;
    }
    if (e.type == NSEventTypeLeftMouseDown) {
        self.selectionDown = e;
        return YES;
    }
    BOOL up = e.type == NSEventTypeLeftMouseUp;
    if (!self.selectionDown || (!up && e.type != NSEventTypeLeftMouseDragged))
        return NO;
    NSPoint a = self.selectionDown.locationInWindow, b = e.locationInWindow;
    if (self.initialShade && hypot(b.x - a.x, b.y - a.y) < 3) {
        if (up) {
            self.selectionDown = nil;
            NSRect r = self.suggested;
            if (!NSIsEmptyRect(r)) {
                NSSize size = v.picture.size;
                CGFloat scale = size.width / v.bounds.size.width;
                NSRect crop = NSIntegralRect(NSMakeRect(r.origin.x * scale, r.origin.y * scale,
                                                         NSWidth(r) * scale, NSHeight(r) * scale));
                [self beginSelection];
                v.selection = NSIntersectionRect(crop, (NSRect){NSZeroPoint, size});
                v.needsDisplay = YES;
                [self updateBar];
            }
        }
        return YES;
    }
    if (self.initialShade)
        [v mouseDown:self.selectionDown];
    [v mouseDragged:e];
    if (up) {
        [v mouseUp:e];
        self.selectionDown = nil;
    }
    return YES;
}
@end

@implementation ZPanel
- (BOOL)canBecomeKeyWindow {
    return YES;
}
- (void)windowDidBecomeKey:(NSNotification *)n {
    _hiddenBar = NO;
    [self placeBar];
}
- (void)windowDidResignKey:(NSNotification *)n {
    [_bar orderOut:nil];
}
- (void)windowDidMove:(NSNotification *)n {
    [self placeBar];
}
- (void)windowDidResize:(NSNotification *)n {
    [self placeBar];
}
- (void)windowWillClose:(NSNotification *)n {
    if (_captureOwner.isVisible && self.isKeyWindow)
        [_captureOwner makeKeyWindow];
    if (_mode == ZScreen) {
        for (ZPanel *note in pins.allValues)
            if (note.captureOwner == self) {
                note.captureOwner = nil;
                note.level = NSFloatingWindowLevel;
                note.bar.level = note.level;
            }
    }
    if (_bar) {
        [self removeChildWindow:_bar];
        [_bar close];
        _bar = nil;
    }
    [pins removeObjectForKey:@(_pinID)];
    ZSend(ZClosed, _pinID, nil);
}
- (BOOL)beginDrag:(NSEvent *)event {
    _dragFrame = self.frame;
    _dragAt = [self convertPointToScreen:event.locationInWindow];
    _edges = 0;
    if (_mode == ZImage) {
        NSPoint p = event.locationInWindow;
        CGFloat w = self.frame.size.width, h = self.frame.size.height;
        if (p.x < MIN(6, w * .2))
            _edges |= 1;
        else if (p.x > w - MIN(6, w * .2))
            _edges |= 2;
        if (p.y < MIN(6, h * .2))
            _edges |= 4;
        else if (p.y > h - MIN(6, h * .2))
            _edges |= 8;
    }
    return _edges != 0;
}
- (void)drag:(NSEvent *)e {
    NSPoint p = [self convertPointToScreen:e.locationInWindow];
    CGFloat dx = p.x - _dragAt.x, dy = p.y - _dragAt.y;
    NSRect r = _dragFrame;
    if (!_edges) {
        [self setFrameOrigin:NSOffsetRect(r, dx, dy).origin];
        return;
    }
    CGFloat w = r.size.width, h = r.size.height;
    CGFloat sx = (_edges & 1 ? -dx : dx) / w, sy = (_edges & 4 ? -dy : dy) / h;
    CGFloat factor = 1 + ((_edges & 3) && (!(_edges & 12) || fabs(sx) > fabs(sy)) ? sx : sy);
    factor = MIN(MAX(24 / MAX(w, h), factor), MAX(1, MIN(4096 / w, 4096 / h)));
    r.size = NSMakeSize(w * factor, h * factor);
    r.origin.x += (w - r.size.width) * (_edges & 1 ? 1 : _edges & 2 ? 0 : .5);
    r.origin.y += (h - r.size.height) * (_edges & 4 ? 1 : _edges & 8 ? 0 : .5);
    [self setFrame:r display:YES];
    [_canvas setNeedsDisplay:YES];
}
- (void)placeBar {
    if (!_bar || !self.isKeyWindow || _hiddenBar || (_canvas && NSIsEmptyRect(_canvas.selection))) {
        [_bar orderOut:nil];
        return;
    }
    NSRect region = self.frame;
    if (_mode == ZScreen)
        region = [self convertRectToScreen:[_canvas convertRect:_canvas.displaySelection toView:nil]];
    NSRect work = (self.screen ?: NSScreen.mainScreen).visibleFrame;
    NSRect r = _bar.frame;
    r.origin.x = MAX(NSMinX(work) + 5, MIN(NSMaxX(region) - r.size.width, NSMaxX(work) - r.size.width - 5));
    r.origin.y = NSMinY(region) - r.size.height - 7;
    if (r.origin.y < NSMinY(work))
        r.origin.y = NSMaxY(region) + 7;
    r.origin.y = MIN(r.origin.y, NSMaxY(work) - r.size.height - 5);
    [_bar setFrame:r display:YES];
    if (!_bar.parentWindow)
        [self addChildWindow:_bar ordered:NSWindowAbove];
    [_bar orderFront:nil];
}
- (void)widthChanged:(NSSlider *)slider {
    NSInteger idx = slider.tag - 50;
    if (idx == 1)
        _canvas.tile = round(slider.doubleValue);
    else
        [_canvas changeWeight:round(slider.doubleValue)];
    NSTextField *label = (NSTextField *)[_bar.contentView viewWithTag:100 + idx];
    label.stringValue = [NSString stringWithFormat:@"%.0f pt", slider.doubleValue];
}
- (void)colorChanged:(NSColorWell *)well {
    if (_canvas.tool == ZMarker)
        _canvas.highlight = well.color;
    else {
        _canvas.ink = well.color;
        _canvas.field.textColor = well.color;
    }
}
- (void)swatch:(NSButton *)sender {
    NSColorWell *well = (NSColorWell *)[_bar.contentView viewWithTag:88];
    well.color = [NSColor colorWithCGColor:sender.layer.backgroundColor];
    [self colorChanged:well];
}
- (void)slider:(NSString *)title
             x:(CGFloat)x
         value:(CGFloat)value
           min:(CGFloat)min
           max:(CGFloat)max
           tag:(NSInteger)tag {
    NSTextField *label = [NSTextField labelWithString:title];
    label.frame = NSMakeRect(x, 9, 44, 18);
    label.textColor = ZInk();
    [_bar.contentView addSubview:label];
    NSSlider *s = [NSSlider sliderWithValue:value
                                   minValue:min
                                   maxValue:max
                                     target:self
                                     action:@selector(widthChanged:)];
    s.tag = 50 + tag;
    s.frame = NSMakeRect(x + 46, 7, 108, 23);
    s.trackFillColor = ZAccent();
    [_bar.contentView addSubview:s];
    NSTextField *pt = [NSTextField labelWithString:@""];
    pt.tag = 100 + tag;
    pt.font = [NSFont monospacedDigitSystemFontOfSize:12 weight:NSFontWeightRegular];
    pt.frame = NSMakeRect(x + 161, 9, 52, 18);
    [_bar.contentView addSubview:pt];
    [self widthChanged:s];
}
- (void)compareTranslation:(id)sender {
    _canvas.translated = !_canvas.translated;
    _canvas.needsDisplay = YES;
    [self updateBar];
}
- (void)translationNote:(id)sender {
    ZOpenNote(_canvas.translation.text, _mode == ZScreen ? self : nil);
}
- (void)aiAction:(NSButton *)sender {
    NSInteger op = sender.tag;
    _aiMenuOpen = NO;
    [self updateBar];
    ZActions(self, _note.string, NULL, op);
}
- (NSString *)allOCRText {
    NSMutableArray<NSString *> *lines = [NSMutableArray arrayWithCapacity:_canvas.ocrBlocks.count];
    for (ZOCRBlock *b in _canvas.ocrBlocks)
        if (b.text.length)
            [lines addObject:b.text];
    return [lines componentsJoinedByString:@"\n"];
}
- (void)copyOCRString:(NSString *)text button:(id)sender restoreTitle:(NSString *)restore highlight:(BOOL)keepHighlight {
    if (!text.length)
        return;
    if (!getenv("ZHEYE_TEST_NO_PASTEBOARD")) {
        NSPasteboard *pb = NSPasteboard.generalPasteboard;
        [pb clearContents];
        [pb setString:text forType:NSPasteboardTypeString];
    }
    ZSend(ZCopyNote, 0, [text dataUsingEncoding:NSUTF8StringEncoding]);
    if ([sender isKindOfClass:NSButton.class]) {
        NSButton *btn = (NSButton *)sender;
        btn.title = @"✓ 已复制";
        btn.contentTintColor = ZAccent();
        btn.layer.backgroundColor = ZSelected().CGColor;
        btn.layer.borderColor = ZAccent().CGColor;
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.2 * NSEC_PER_SEC)),
                       dispatch_get_main_queue(), ^{
                           btn.title = restore;
                           btn.contentTintColor = keepHighlight ? ZAccent() : ZInk();
                           btn.layer.backgroundColor = keepHighlight ? ZSelected().CGColor : NSColor.clearColor.CGColor;
                           btn.layer.borderColor = keepHighlight ? [ZAccent() colorWithAlphaComponent:0.55].CGColor : ZBorder().CGColor;
                       });
    }
    if (!getenv("ZHEYE_TEST_NO_PASTEBOARD")) {
        NSUInteger count = 0;
        for (NSUInteger i = 0; i < text.length; i++) {
            unichar u = [text characterAtIndex:i];
            if (![[NSCharacterSet whitespaceAndNewlineCharacterSet] characterIsMember:u])
                count++;
        }
        NSPanel *toast = ZPlate(NSMakeSize(188, 34));
        toast.level = self.level + 2;
        NSString *msg = [NSString stringWithFormat:@"✓ 已复制文字（%lu 字）", (unsigned long)MAX((NSUInteger)1, count)];
        NSTextField *label = [NSTextField labelWithString:msg];
        label.font = [NSFont systemFontOfSize:12.5 weight:NSFontWeightMedium];
        label.textColor = ZInk();
        label.alignment = NSTextAlignmentCenter;
        label.frame = NSMakeRect(8, 8, 172, 18);
        [toast.contentView addSubview:label];
        NSRect work = (self.screen ?: NSScreen.mainScreen).visibleFrame;
        [toast setFrameOrigin:NSMakePoint(NSMidX(work) - 94, NSMaxY(work) - 62)];
        [toast orderFrontRegardless];
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.25 * NSEC_PER_SEC)),
                       dispatch_get_main_queue(), ^{
                           [toast close];
                       });
    }
}
- (void)ocrCopySelected:(id)sender {
    NSString *text = [_canvas selectedOCRText];
    if (!text.length)
        text = [self allOCRText];
    [self copyOCRString:text button:sender restoreTitle:@"复制选中" highlight:YES];
}
- (void)ocrCopyAll:(id)sender {
    [self copyOCRString:[self allOCRText] button:sender restoreTitle:@"复制全部" highlight:NO];
}
- (void)ocrSelectAll:(id)sender {
    (void)sender;
    [_canvas selectAllOCR];
    [self updateBar];
}
- (void)ocrToNote:(id)sender {
    (void)sender;
    NSString *text = [_canvas selectedOCRCharCount] ? [_canvas selectedOCRText] : [self allOCRText];
    if (text.length) {
        ZPanel *owner = _mode == ZScreen ? self : nil;
        _canvas.ocrActive = NO;
        _canvas.ocrBlocks = nil;
        [_canvas.window invalidateCursorRectsForView:_canvas];
        _canvas.needsDisplay = YES;
        [self updateBar];
        ZOpenNote(text, owner);
    }
}
- (void)ocrExit:(id)sender {
    (void)sender;
    _canvas.ocrActive = NO;
    _canvas.ocrBusy = NO;
    _canvas.ocrBlocks = nil;
    [_canvas.window invalidateCursorRectsForView:_canvas];
    _canvas.needsDisplay = YES;
    [self updateBar];
}
- (void)runLocalOCR {
    if (_mode == ZNote || _mode == ZFile || NSIsEmptyRect(_canvas.selection))
        return;
    if (_canvas.ocrActive) {
        [self ocrExit:nil];
        return;
    }
    _aiMenuOpen = NO;
    CGImageRef img = [_canvas renderSource];
    if (!img)
        return;
    _canvas.ocrBusy = YES;
    _canvas.ocrActive = YES;
    _canvas.ocrBlocks = nil;
    [_canvas.window invalidateCursorRectsForView:_canvas];
    [self updateBar];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        NSArray<ZOCRBlock *> *blocks = ZRecognizeBlocks(img);
        CGImageRelease(img);
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!self.isVisible)
                return;
            self.canvas.ocrBusy = NO;
            if (blocks.count) {
                self.canvas.ocrBlocks = blocks;
                self.canvas.ocrActive = YES;
                [self.canvas.window invalidateCursorRectsForView:self.canvas];
                self.canvas.needsDisplay = YES;
                [self updateBar];
            } else {
                self.canvas.ocrActive = NO;
                [self.canvas.window invalidateCursorRectsForView:self.canvas];
                [self updateBar];
                ZFail(@"未在选区中识别到文字");
            }
        });
    });
}
- (void)updateBar {
    if (_mode == ZFile)
        return;
    NSUInteger selChars = (_canvas.ocrActive && !_canvas.ocrBusy) ? [_canvas selectedOCRCharCount] : 0;
    NSInteger ocrState = _canvas.ocrActive
        ? (_canvas.ocrBusy ? 1000 : (2000 + (NSInteger)_canvas.ocrBlocks.count * 10000 + (NSInteger)MIN(selChars, (NSUInteger)9999)))
        : 0;
    NSInteger layout = _canvas.tool + 1 + (_canvas.translation ? (_canvas.translated ? 20 : 40) : 0) + (_aiMenuOpen ? 100 : 0) + ocrState;
    if (_bar && _mode != ZNote && _bar.contentView.identifier.integerValue == layout) {
        for (NSView *v in _bar.contentView.subviews) {
            if (![v isKindOfClass:NSButton.class])
                continue;
            NSButton *button = (NSButton *)v;
            if (button.tag == ZUndo)
                button.enabled = _canvas.canUndo;
            if (button.tag == ZRedo)
                button.enabled = _canvas.canRedo;
            if (button.tag == ZScroll)
                button.enabled = _mode == ZScreen && !_canvas.hasMarks;
        }
        [self placeBar];
        return;
    }
    if (_bar) {
        [self removeChildWindow:_bar];
        [_bar orderOut:nil];
    }
    BOOL note = _mode == ZNote;
    BOOL showAI = _aiMenuOpen;
    BOOL showOCR = !note && _canvas.ocrActive;
    BOOL options = showAI || showOCR || (!note && _canvas.tool != ZMove);
    NSArray *items = note ? @[ @(ZAI), @(ZCopy), @(ZClose) ] : @[
        @(ZMove), @(ZBox), @(ZArrow), @(ZLine), @(ZPen), @(ZMarker), @(ZMosaic), @(ZText), @(-1), @(ZUndo),
        @(ZRedo), @(-1), @(ZScroll), @(ZOCR), @(ZAI), @(ZClose), @(ZPin), @(ZSave), @(ZCopy)
    ];
    NSArray *symbols = @[
        @"arrow.up.and.down.and.arrow.left.and.right", @"rectangle", @"arrow.up.right", @"line.diagonal",
        @"pencil", @"highlighter", @"square.grid.3x3.fill", @"textformat", @"arrow.uturn.backward",
        @"arrow.uturn.forward", @"arrow.up.and.down.square", @"text.viewfinder", @"sparkles", @"xmark", @"pin",
        @"arrow.down.to.line", @"doc.on.doc", @"clock"
    ];
    NSArray *tips = @[
        @"移动或调整选区  V", @"矩形  R", @"箭头  A", @"直线  L", @"画笔  P", @"记号笔  H", @"涂抹马赛克  M",
        @"文字  T", @"撤销  ⌘Z", @"重做  ⇧⌘Z", @"滚动截图  G", @"本机离线文字提取  O", @"AI 读图、翻译、提取、总结", @"关闭  Esc",
        @"钉到桌面  ⌘T", @"另存为  ⌘S", @"复制  ⌘C", @"存入剪贴板历史  ⌘S"
    ];
    CGFloat barWidth = note ? (showAI ? 264 : 112) : (_canvas.translation ? 702 : 574);
    _bar = ZPlate(NSMakeSize(barWidth, options ? 80 : 42));
    _bar.level = self.level;
    NSView *v = _bar.contentView;
    v.identifier = @(layout).stringValue;
    CGFloat x = 7;
    if (_canvas.translation) {
        NSButton *compare = ZButton(v, x, @"rectangle.split.2x1", @"在原图与译文之间切换", self,
                                    @selector(compareTranslation:));
        [compare setFrameSize:NSMakeSize(87, 30)];
        compare.font = [NSFont systemFontOfSize:13 weight:NSFontWeightMedium];
        compare.title = _canvas.translated ? @" 看原图" : @" 看译文";
        compare.imagePosition = NSImageLeft;
        compare.imageHugsTitle = YES;
        compare.layer.borderWidth = 1;
        compare.layer.borderColor = ZBorder().CGColor;
        compare.contentTintColor = ZInk();
        ZButton(v, x + 89, @"note.text", @"将译文打开为便签", self, @selector(translationNote:));
        x += 128;
    }
    for (NSNumber *item in items) {
        NSInteger i = item.integerValue;
        if (i < 0) {
            NSBox *separator = [NSBox new];
            separator.boxType = NSBoxSeparator;
            separator.frame = NSMakeRect(x + 4, v.bounds.size.height - 34, 1, 26);
            [v addSubview:separator];
            x += 9;
            continue;
        }
        NSString *tip = tips[i], *symbol = symbols[i];
        if (i == ZScroll && _mode != ZScreen)
            tip = @"滚动截图仅用于屏幕选区";
        if (i == ZScroll && _mode == ZScreen)
            tip = @"滚动截图  G（标注前使用）";
        if (_mode == ZImage && i == ZMove)
            tip = @"拖动图片或标注  V";
        if (_mode == ZImage && i == ZPin) {
            tip = @"隐藏工具条  Tab";
            symbol = @"pin.fill";
        }
        if (showOCR && i == ZCopy)
            tip = @"复制截图图片";
        NSButton *button = ZButton(v, x, symbol, tip, self, @selector(button:));
        button.tag = i;
        if (i == ZScroll)
            button.enabled = _mode == ZScreen && !_canvas.hasMarks;
        if (i == ZUndo)
            button.enabled = _canvas.canUndo;
        if (i == ZRedo)
            button.enabled = _canvas.canRedo;
        if ((!note && !_aiMenuOpen && !showOCR && i == _canvas.tool) || (_aiMenuOpen && i == ZAI) ||
            (showOCR && i == ZOCR) || (!showOCR && i == ZCopy) || (_mode == ZImage && i == ZPin)) {
            button.layer.backgroundColor = selected().CGColor;
            button.contentTintColor = ZAccent();
        }
        x += 32;
    }
    if (showOCR) {
        NSBox *sep = [NSBox new];
        sep.boxType = NSBoxSeparator;
        sep.frame = NSMakeRect(10, 37, NSWidth(v.bounds) - 20, 1);
        [v addSubview:sep];
        NSString *statusText = _canvas.ocrBusy
            ? @"Vision OCR · 正在识别文字…"
            : selChars
                ? [NSString stringWithFormat:@"已选 %lu 字 · 按 ⌘C 复制", (unsigned long)selChars]
                : [NSString stringWithFormat:@"Vision OCR · 已识别 %lu 处 · 划选或框选文字",
                                             (unsigned long)_canvas.ocrBlocks.count];
        NSTextField *info = [NSTextField labelWithString:statusText];
        info.font = [NSFont systemFontOfSize:12.5];
        info.textColor = [ZInk() colorWithAlphaComponent:0.75];
        info.lineBreakMode = NSLineBreakByTruncatingTail;
        NSMutableArray<NSArray *> *btns = [NSMutableArray array];
        if (selChars)
            [btns addObject:@[ @"复制选中", NSStringFromSelector(@selector(ocrCopySelected:)), @(72), @(78), @YES, @"复制选中的文字  ⌘C" ]];
        [btns addObjectsFromArray:@[
            @[ @"复制全部", NSStringFromSelector(@selector(ocrCopyAll:)), @(68), @(77), @NO, @"复制识别到的全部文字" ],
            @[ @"转便签", NSStringFromSelector(@selector(ocrToNote:)), @(58), @(79), @NO, @"将选中或全部文字打开为便签" ],
            @[ @"退出", NSStringFromSelector(@selector(ocrExit:)), @(48), @(80), @NO, @"退出文字提取  Esc" ],
        ]];
        CGFloat rightX = NSWidth(v.bounds) - 10;
        for (NSArray *spec in btns.reverseObjectEnumerator) {
            CGFloat bw = [spec[2] doubleValue];
            BOOL hi = [spec[4] boolValue];
            rightX -= bw;
            NSButton *b = [[ZBarButton alloc] initWithFrame:NSMakeRect(rightX, 6, bw, 25)];
            b.title = spec[0];
            b.tag = [spec[3] integerValue];
            b.toolTip = spec[5];
            b.font = [NSFont systemFontOfSize:12 weight:NSFontWeightMedium];
            b.bordered = NO;
            b.wantsLayer = YES;
            b.layer.cornerRadius = 6;
            b.layer.borderWidth = 0.85;
            b.layer.borderColor = hi ? [ZAccent() colorWithAlphaComponent:0.55].CGColor : ZBorder().CGColor;
            b.layer.backgroundColor = hi ? ZSelected().CGColor : NSColor.clearColor.CGColor;
            b.contentTintColor = hi ? ZAccent() : ZInk();
            b.target = self;
            b.action = NSSelectorFromString(spec[1]);
            // Keep "退出" (tag 80) enabled even while Vision OCR is busy so users can always cancel.
            b.enabled = !_canvas.ocrBusy || b.tag == 80;
            [v addSubview:b];
            rightX -= 6;
        }
        CGFloat infoX = 14;
        if (_canvas.ocrBusy) {
            NSProgressIndicator *spinner = [[NSProgressIndicator alloc] initWithFrame:NSMakeRect(14, 11, 14, 14)];
            spinner.style = NSProgressIndicatorStyleSpinning;
            spinner.controlSize = NSControlSizeMini;
            [spinner startAnimation:nil];
            [v addSubview:spinner];
            infoX = 34;
        }
        info.frame = NSMakeRect(infoX, 9, MAX(80, rightX - infoX - 4), 18);
        [v addSubview:info];
    } else if (showAI) {
        NSBox *sep = [NSBox new];
        sep.boxType = NSBoxSeparator;
        sep.frame = NSMakeRect(10, 37, NSWidth(v.bounds) - 20, 1);
        [v addSubview:sep];
        NSArray<NSArray *> *ops = note ? @[
            @[ @(ZTranslate), @"character.bubble", @"翻译", @"翻译文本" ],
            @[ @(ZExtract), @"list.bullet.rectangle", @"提取", @"提取关键信息" ],
            @[ @(ZSummarize), @"text.alignleft", @"总结", @"总结文本" ],
        ] : @[
            @[ @(ZVisionOCR), @"doc.text.viewfinder", @"识别", @"识别图中文字（AI 读图）" ],
            @[ @(ZVisionTranslate), @"character.bubble", @"翻译", @"翻译图中文字（AI 读图）" ],
            @[ @(ZVisionExtract), @"list.bullet.rectangle", @"提取", @"提取图中信息（AI 读图）" ],
            @[ @(ZVisionSummarize), @"text.alignleft", @"总结", @"总结图中内容（AI 读图）" ],
        ];
        CGFloat btnW = 72, gap = 6;
        CGFloat totalW = ops.count * btnW + (ops.count - 1) * gap;
        CGFloat startX = (NSWidth(v.bounds) - totalW) / 2;
        for (NSArray *spec in ops) {
            NSInteger op = [spec[0] integerValue];
            NSString *sym = spec[1], *title = spec[2], *tip = spec[3];
            NSButton *b = [[ZBarButton alloc] initWithFrame:NSMakeRect(startX, 5, btnW, 28)];
            NSImage *img = [NSImage imageWithSystemSymbolName:sym accessibilityDescription:tip];
            b.image = [img imageWithSymbolConfiguration:[NSImageSymbolConfiguration
                                                            configurationWithPointSize:13
                                                                                weight:NSFontWeightMedium]];
            b.title = [@" " stringByAppendingString:title];
            b.font = [NSFont systemFontOfSize:12.5 weight:NSFontWeightMedium];
            b.imagePosition = NSImageLeft;
            b.imageHugsTitle = YES;
            b.bordered = NO;
            b.contentTintColor = ZInk();
            b.toolTip = tip;
            b.tag = op;
            b.target = self;
            b.action = @selector(aiAction:);
            b.wantsLayer = YES;
            b.layer.cornerRadius = 6;
            b.layer.borderWidth = 0.8;
            b.layer.borderColor = ZBorder().CGColor;
            [v addSubview:b];
            startX += btnW + gap;
        }
    } else if (options) {
        NSBox *sep = [NSBox new];
        sep.boxType = NSBoxSeparator;
        sep.frame = NSMakeRect(10, 37, NSWidth(v.bounds) - 20, 1);
        [v addSubview:sep];
        CGFloat inset = (NSWidth(v.bounds) - 542) / 2;
        BOOL text = _canvas.tool == ZText, mosaic = _canvas.tool == ZMosaic;
        [self slider:text ? @"字号" : @"粗细"
                   x:16 + inset
               value:_canvas.weight
                 min:text     ? 10
                     : mosaic ? 8
                              : 1
                 max:text                      ? 72
                     : mosaic                  ? 100
                     : _canvas.tool == ZMarker ? 48
                                               : 20
                 tag:0];
        if (mosaic)
            [self slider:@"像素块" x:258 + inset value:_canvas.tile min:5 max:24 tag:1];
        else {
            CGFloat left = 244 + inset;
            for (NSColor *c in @[
                     NSColor.systemRedColor, NSColor.systemOrangeColor, NSColor.systemYellowColor,
                     NSColor.systemGreenColor, NSColor.systemBlueColor, ZInk(), NSColor.whiteColor
                 ]) {
                NSButton *swatch = [[ZBarButton alloc] initWithFrame:NSMakeRect(left, 10, 16, 16)];
                swatch.title = @"";
                swatch.bordered = NO;
                swatch.wantsLayer = YES;
                swatch.layer.backgroundColor = c.CGColor;
                swatch.layer.cornerRadius = 8;
                swatch.layer.borderWidth = .6;
                swatch.layer.borderColor = line().CGColor;
                swatch.target = self;
                swatch.action = @selector(swatch:);
                [v addSubview:swatch];
                left += 29;
            }
            NSColorWell *well = [[NSColorWell alloc] initWithFrame:NSMakeRect(472 + inset, 8, 34, 20)];
            well.color = _canvas.tool == ZMarker ? _canvas.highlight : _canvas.ink;
            well.tag = 88;
            well.target = self;
            well.action = @selector(colorChanged:);
            [v addSubview:well];
        }
    }
    [self addChildWindow:_bar ordered:NSWindowAbove];
    [self placeBar];
}
- (void)button:(NSButton *)sender {
    [self performTool:sender.tag];
}
- (void)performTool:(ZTool)tool {
    [_canvas commitText];
    if (tool == ZClose) {
        [self close];
        return;
    }
    if (tool == ZOCR) {
        [self runLocalOCR];
        return;
    }
    if (tool == ZAI) {
        _canvas.ocrActive = NO;
        _aiMenuOpen = !_aiMenuOpen;
        [self updateBar];
        return;
    }
    if (_aiMenuOpen) {
        _aiMenuOpen = NO;
    }
    if (_mode == ZNote) {
        if (tool == ZCopy && [_note.string isEqualToString:_original] && _pinID)
            ZSend(ZOriginal, _pinID, nil);
        else if ((tool == ZSave || tool == ZSaveNote || tool == ZCopy) && _note.string.length)
            ZSend(tool == ZCopy ? ZCopyNote : ZNewNote, 0,
                  [_note.string dataUsingEncoding:NSUTF8StringEncoding]);
        return;
    }
    if (_mode == ZFile) {
        if (tool == ZCopy)
            ZSend(ZOriginal, _pinID, nil);
        return;
    }
    if (tool <= ZText) {
        if (_canvas.ocrActive) {
            _canvas.ocrActive = NO;
            _canvas.ocrBlocks = nil;
        }
        [_canvas selectTool:tool];
        return;
    }
    if (tool == ZUndo || tool == ZRedo) {
        [_canvas undo:tool == ZRedo];
        return;
    }
    if (NSIsEmptyRect(_canvas.selection))
        return;
    if (tool == ZScroll) {
        if (_mode != ZScreen || _canvas.hasMarks) {
            NSBeep();
            return;
        }
        NSRect r = [self convertRectToScreen:[_canvas convertRect:_canvas.displaySelection toView:nil]];
        if (r.size.width < 32 || r.size.height < 64) {
            NSBeep();
            return;
        }
        NSScreen *screen = self.screen;
        [self close];
        ZBeginScroll(screen, r);
        return;
    }
    if (tool == ZPin && _mode == ZImage) {
        _hiddenBar = YES;
        [self placeBar];
        return;
    }
    BOOL pin = tool == ZPin;
    CGImageRef image = [_canvas render:!pin];
    if (!image) {
        ZFail(@"无法生成图片");
        return;
    }
    if (pin) {
        NSRect exact = NSZeroRect;
        if (_mode == ZScreen)
            exact = [self convertRectToScreen:[_canvas convertRect:_canvas.displaySelection toView:nil]];
        ZPanel *target = openImage(image, ZImage, self.screen, exact);
        pulse(target);
        [_canvas copyMarksTo:target.canvas];
        if (saveCapture) {
            CGImageRef full = [_canvas render:YES];
            if (full) {
                ZOutput(full, ZShotHistory);
                CGImageRelease(full);
            }
        }
    } else {
        BOOL save = tool == ZSave;
        ZOutput(image, _mode == ZImage ? (save ? ZPinSave : ZPinCopy) : (save ? ZShotSave : ZShotCopy));
    }
    CGImageRelease(image);
    if (_mode != ZImage)
        [self close];
}
- (BOOL)performKeyEquivalent:(NSEvent *)e {
    if (e.modifierFlags & NSEventModifierFlagCommand) {
        NSString *key = e.charactersIgnoringModifiers.lowercaseString;
        if ([key isEqual:@"w"]) {
            [self close];
            return YES;
        }
        if ([key isEqual:@"s"]) {
            [self performTool:ZSave];
            return YES;
        }
        if (_canvas.field || _note) {
            NSTextView *text = _note ?: _canvas.field;
            if ([key isEqual:@"a"]) {
                [text selectAll:nil];
                return YES;
            }
            if ([key isEqual:@"v"]) {
                [text paste:nil];
                return YES;
            }
            if ([key isEqual:@"x"]) {
                [text cut:nil];
                return YES;
            }
            if ([key isEqual:@"z"]) {
                if (e.modifierFlags & NSEventModifierFlagShift)
                    [text.undoManager redo];
                else
                    [text.undoManager undo];
                return YES;
            }
            if ([key isEqual:@"c"] && text.selectedRange.length) {
                [text copy:nil];
                return YES;
            }
        }
        if (_canvas.ocrActive) {
            if ([key isEqual:@"a"]) {
                [self ocrSelectAll:nil];
                return YES;
            }
            if ([key isEqual:@"c"]) {
                if ([_canvas selectedOCRCharCount])
                    [self ocrCopySelected:[_bar.contentView viewWithTag:78]];
                else
                    [self ocrCopyAll:[_bar.contentView viewWithTag:77]];
                return YES;
            }
        }
        if ([key isEqual:@"c"]) {
            [self performTool:ZCopy];
            return YES;
        }
        if ([key isEqual:@"t"]) {
            [self performTool:ZPin];
            return YES;
        }
        if ([key isEqual:@"z"]) {
            [self performTool:e.modifierFlags & NSEventModifierFlagShift ? ZRedo : ZUndo];
            return YES;
        }
    }
    return [super performKeyEquivalent:e];
}
- (void)beginSelection {
    if (!_initialShade)
        return;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    [_initialShade removeFromSuperlayer];
    _initialShade = nil;
    _windowRects = nil;
    _suggested = NSZeroRect;
    _canvas.hidden = NO;
    [self makeFirstResponder:_canvas];
    [self invalidateCursorRectsForView:self.contentView];
    [CATransaction commit];
}
- (void)sendEvent:(NSEvent *)e {
    if ((_initialShade || _selectionDown) && [self handleRecommendation:e])
        return;
    if (e.type == NSEventTypeKeyDown && !_canvas.field && !(_note && _note.hasMarkedText)) {
        if (e.keyCode == 53) {
            if (_canvas.ocrActive)
                [self ocrExit:nil];
            else
                [self close];
            return;
        }
        if (e.keyCode == 48) {
            _hiddenBar = !_hiddenBar;
            [self placeBar];
            return;
        }
    }
    [super sendEvent:e];
}
- (void)keyDown:(NSEvent *)e {
    if (!_canvas) {
        [super keyDown:e];
        return;
    }
    if (e.keyCode == 36) {
        if (_canvas.ocrActive) {
            if ([_canvas selectedOCRCharCount])
                [self ocrCopySelected:[_bar.contentView viewWithTag:78]];
            else
                [self ocrCopyAll:[_bar.contentView viewWithTag:77]];
        } else {
            [self performTool:ZCopy];
        }
        return;
    }
    if (e.keyCode == 51 || e.keyCode == 117) {
        [_canvas removeSelected];
        return;
    }
    NSString *key = e.charactersIgnoringModifiers.lowercaseString;
    BOOL dec = e.keyCode == 33 || [key isEqual:@"["] || [key isEqual:@"【"];
    BOOL inc = e.keyCode == 30 || [key isEqual:@"]"] || [key isEqual:@"】"];
    if ((dec || inc) && _canvas.tool != ZMove) {
        CGFloat minW = _canvas.tool == ZText ? 10 : (_canvas.tool == ZMosaic ? 8 : 1);
        CGFloat maxW = _canvas.tool == ZText ? 72
                     : _canvas.tool == ZMosaic ? 100
                     : _canvas.tool == ZMarker ? 48
                                               : 20;
        CGFloat step = _canvas.tool == ZMosaic ? 4
                     : (_canvas.tool == ZMarker || _canvas.tool == ZText) ? 2
                                                                          : 1;
        if (e.modifierFlags & NSEventModifierFlagShift)
            step *= 2;
        CGFloat next = MAX(minW, MIN(maxW, round(_canvas.weight + (dec ? -step : step))));
        [_canvas changeWeight:next];
        NSSlider *slider = (NSSlider *)[_bar.contentView viewWithTag:50];
        if ([slider isKindOfClass:NSSlider.class])
            slider.doubleValue = next;
        NSTextField *label = (NSTextField *)[_bar.contentView viewWithTag:100];
        if ([label isKindOfClass:NSTextField.class])
            label.stringValue = [NSString stringWithFormat:@"%.0f pt", next];
        [_canvas setNeedsDisplay:YES];
        return;
    }
    if ([key isEqual:@"c"] && _mode == ZScreen && _canvas.picture && !_canvas.ocrActive) {
        NSPoint loc = [_canvas convertPoint:[self mouseLocationOutsideOfEventStream] fromView:nil];
        CGImageRef img = [_canvas.picture CGImageForProposedRect:NULL context:nil hints:nil];
        if (img) {
            CGFloat sx = CGImageGetWidth(img) / MAX(1, _canvas.bounds.size.width);
            CGFloat sy = CGImageGetHeight(img) / MAX(1, _canvas.bounds.size.height);
            NSInteger px = (NSInteger)floor(loc.x * sx);
            NSInteger py = (NSInteger)floor(loc.y * sy);
            px = MAX(0, MIN((NSInteger)CGImageGetWidth(img) - 1, px));
            py = MAX(0, MIN((NSInteger)CGImageGetHeight(img) - 1, py));
            CGRect cropRect = CGRectMake(px, py, 1, 1);
            CGImageRef dot = CGImageCreateWithImageInRect(img, cropRect);
            if (dot) {
                uint8_t rgba[4] = {0};
                CGColorSpaceRef cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
                CGContextRef c = CGBitmapContextCreate(rgba, 1, 1, 8, 4, cs,
                                                       (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
                CGColorSpaceRelease(cs);
                if (c) {
                    CGContextDrawImage(c, CGRectMake(0, 0, 1, 1), dot);
                    CGContextRelease(c);
                    NSString *hex = [NSString stringWithFormat:@"#%02X%02X%02X", rgba[0], rgba[1], rgba[2]];
                    NSPasteboard *pb = NSPasteboard.generalPasteboard;
                    [pb clearContents];
                    [pb setString:hex forType:NSPasteboardTypeString];
                    NSPanel *toast = ZPlate(NSMakeSize(176, 36));
                    toast.level = self.level + 2;
                    NSView *dotView = [[NSView alloc] initWithFrame:NSMakeRect(12, 10, 16, 16)];
                    dotView.wantsLayer = YES;
                    dotView.layer.cornerRadius = 4;
                    dotView.layer.borderWidth = 0.8;
                    dotView.layer.borderColor = ZBorder().CGColor;
                    dotView.layer.backgroundColor = [NSColor colorWithSRGBRed:rgba[0] / 255.0
                                                                        green:rgba[1] / 255.0
                                                                         blue:rgba[2] / 255.0
                                                                        alpha:1.0].CGColor;
                    [toast.contentView addSubview:dotView];
                    NSTextField *label = [NSTextField labelWithString:[NSString stringWithFormat:@"已复制 %@", hex]];
                    label.font = [NSFont monospacedSystemFontOfSize:12.5 weight:NSFontWeightMedium];
                    label.frame = NSMakeRect(36, 9, 130, 18);
                    [toast.contentView addSubview:label];
                    NSRect work = (self.screen ?: NSScreen.mainScreen).visibleFrame;
                    [toast setFrameOrigin:NSMakePoint(NSMidX(work) - 88, NSMaxY(work) - 62)];
                    [toast orderFrontRegardless];
                    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.6 * NSEC_PER_SEC)),
                                   dispatch_get_main_queue(), ^{
                                       [toast close];
                                   });
                }
                CGImageRelease(dot);
            }
        }
        return;
    }
    if ([key isEqual:@"o"] && _mode != ZNote && _mode != ZFile && !NSIsEmptyRect(_canvas.selection)) {
        [self runLocalOCR];
        return;
    }
    if ([key isEqual:@"g"]) {
        [self performTool:ZScroll];
        return;
    }
    if (key.length == 1) {
        NSRange r = [@"vralphmt" rangeOfString:key];
        if (r.location != NSNotFound) {
            [self performTool:r.location];
            return;
        }
    }
    [super keyDown:e];
}
@end
static ZPanel *panel(ZMode mode, NSRect frame) {
    ZPanel *p = [[ZPanel alloc] initWithContentRect:frame
                                          styleMask:borderless
                                            backing:NSBackingStoreBuffered
                                              defer:NO];
    p.pinID = nextPinID++;
    p.mode = mode;
    p.releasedWhenClosed = NO;
    p.delegate = p;
    p.level = mode == ZScreen ? NSStatusWindowLevel : NSFloatingWindowLevel;
    p.hidesOnDeactivate = NO;
    p.hasShadow = mode != ZScreen;
    p.animationBehavior = mode == ZScreen ? NSWindowAnimationBehaviorNone : NSWindowAnimationBehaviorDefault;
    p.appearance = ZAppearance();
    p.collectionBehavior =
        NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary;
    if (!pins)
        pins = [NSMutableDictionary dictionary];
    pins[@(p.pinID)] = p;
    return p;
}
static void present(ZPanel *p) {
    [p makeKeyAndOrderFront:nil];
    [p makeFirstResponder:p.note ?: p.contentView];
    [p updateBar];
}
static ZPanel *openImage(CGImageRef image, ZMode mode, NSScreen *screen, NSRect exact) {
    screen = screen ?: currentScreen();
    NSSize pixels = NSMakeSize(CGImageGetWidth(image), CGImageGetHeight(image));
    NSRect work = screen.visibleFrame, frame = screen.frame;
    CGFloat scale = 1 / MAX(1, screen.backingScaleFactor);
    if (mode == ZImage) {
        scale = MIN(scale, MIN(work.size.width * .29 / pixels.width, work.size.height * .36 / pixels.height));
        frame = NSIsEmptyRect(exact) ? placement(work, NSMakeSize(MAX(1, round(pixels.width * scale)),
                                                                  MAX(1, round(pixels.height * scale))))
                                     : exact;
    } else if (mode == ZLong) {
        CGFloat w = MIN(work.size.width * .75, MAX(pixels.width * scale, 560));
        CGFloat h = work.size.height * .72;
        frame = NSMakeRect(NSMidX(work) - w / 2, NSMidY(work) - h / 2, w, h);
    }
    ZPanel *p = panel(mode, frame);
    NSSize size = frame.size;
    if (mode == ZLong) {
        scale = MIN(scale, size.width / pixels.width);
        size = NSMakeSize(pixels.width * scale, pixels.height * scale);
    }
    ZCanvas *canvas = [[ZCanvas alloc] initWithFrame:(NSRect){NSZeroPoint, size}];
    canvas.picture = [[NSImage alloc] initWithCGImage:image size:pixels];
    if (mode != ZScreen)
        canvas.selection = (NSRect){NSZeroPoint, pixels};
    p.canvas = canvas;
    if (mode == ZLong) {
        NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:(NSRect){NSZeroPoint, frame.size}];
        scroll.hasVerticalScroller = YES;
        scroll.documentView = canvas;
        scroll.backgroundColor = NSColor.windowBackgroundColor;
        p.contentView = scroll;
        [canvas scrollPoint:NSZeroPoint];
    } else {
        // Keep the immutable display frame on its own layer. Pointer movement
        // invalidates the annotations only, never the underlying Retina image.
        NSView *surface = [[ZImageSurface alloc] initWithFrame:(NSRect){NSZeroPoint, size}];
        CALayer *base = [CALayer layer];
        base.contents = (__bridge id)image;
        base.contentsGravity = kCAGravityResize;
        surface.wantsLayer = YES;
        base.frame = surface.bounds;
        base.autoresizingMask = kCALayerWidthSizable | kCALayerHeightSizable;
        [surface.layer addSublayer:base];
        // The first frame requires no full-screen CPU drawing. Allocate the
        // interactive overlay backing store only on the first selection.
        if (mode == ZScreen) {
            CAShapeLayer *shade = [CAShapeLayer layer];
            shade.frame = surface.bounds;
            shade.fillColor = [NSColor colorWithWhite:0 alpha:.44].CGColor;
            shade.fillRule = kCAFillRuleEvenOdd;
            CALayer *edge = [CALayer layer];
            edge.borderColor = [NSColor colorWithSRGBRed:.3 green:.71 blue:1 alpha:1].CGColor;
            edge.borderWidth = 2;
            [shade addSublayer:edge];
            CATextLayer *hint = [CATextLayer layer];
            hint.contentsScale = screen.backingScaleFactor;
            hint.fontSize = 14;
            hint.backgroundColor = [NSColor colorWithWhite:.12 alpha:.8].CGColor;
            hint.cornerRadius = 8;
            hint.masksToBounds = YES;
            hint.alignmentMode = kCAAlignmentCenter;
            hint.foregroundColor = NSColor.whiteColor.CGColor;
            [shade addSublayer:hint];
            [surface.layer addSublayer:shade];
            p.initialShade = shade;
            p.acceptsMouseMovedEvents = YES;
            [p showSuggestion:NSZeroRect];
            canvas.hidden = YES;
        }
        canvas.wantsLayer = YES;
        canvas.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        [surface addSubview:canvas];
        p.contentView = surface;
    }
    [p makeKeyAndOrderFront:nil];
    if (!canvas.hidden)
        [p makeFirstResponder:canvas];
    if (mode != ZScreen)
        [p updateBar];
    return p;
}
ZPanel *ZOpenImage(CGImageRef image, ZMode mode, NSScreen *s) { return openImage(image, mode, s, NSZeroRect); }
static NSAttributedString *renderMarkdown(NSString *raw) {
    NSMutableAttributedString *out = [NSMutableAttributedString new];
    NSColor *ink = ZInk();
    NSColor *codeBg = [NSColor colorWithWhite:0.5 alpha:0.14];
    NSFont *bodyFont = [NSFont systemFontOfSize:14.5];
    NSFont *boldFont = [NSFont boldSystemFontOfSize:14.5];
    NSFont *monoFont = [NSFont monospacedSystemFontOfSize:13 weight:NSFontWeightRegular];
    NSMutableParagraphStyle *para = [NSMutableParagraphStyle new];
    para.lineSpacing = 3.0;
    para.paragraphSpacing = 3.0;
    BOOL inCode = NO;
    NSArray<NSString *> *lines = [raw componentsSeparatedByString:@"\n"];
    for (NSUInteger idx = 0; idx < lines.count; idx++) {
        NSString *line = lines[idx];
        NSString *trimmed = [line stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceCharacterSet];
        if ([trimmed hasPrefix:@"```"]) {
            inCode = !inCode;
            continue;
        }
        NSMutableAttributedString *attrLine = nil;
        if (inCode) {
            attrLine = [[NSMutableAttributedString alloc]
                initWithString:line
                    attributes:@{
                        NSFontAttributeName : monoFont,
                        NSForegroundColorAttributeName : ink,
                        NSBackgroundColorAttributeName : codeBg,
                        NSParagraphStyleAttributeName : para
                    }];
        } else {
            NSFont *lineFont = bodyFont;
            NSString *content = line;
            if ([trimmed hasPrefix:@"### "]) {
                lineFont = [NSFont boldSystemFontOfSize:15.5];
                content = [trimmed substringFromIndex:4];
            } else if ([trimmed hasPrefix:@"## "]) {
                lineFont = [NSFont boldSystemFontOfSize:16.5];
                content = [trimmed substringFromIndex:3];
            } else if ([trimmed hasPrefix:@"# "]) {
                lineFont = [NSFont boldSystemFontOfSize:18.0];
                content = [trimmed substringFromIndex:2];
            } else if ([trimmed hasPrefix:@"- "] || [trimmed hasPrefix:@"* "]) {
                content = [@"• " stringByAppendingString:[trimmed substringFromIndex:2]];
            }
            attrLine = [[NSMutableAttributedString alloc]
                initWithString:content
                    attributes:@{
                        NSFontAttributeName : lineFont,
                        NSForegroundColorAttributeName : ink,
                        NSParagraphStyleAttributeName : para
                    }];
            // Inline **bold**
            NSRegularExpression *boldRe =
                [NSRegularExpression regularExpressionWithPattern:@"\\*\\*(.+?)\\*\\*" options:0 error:nil];
            NSArray<NSTextCheckingResult *> *boldMatches =
                [boldRe matchesInString:attrLine.string options:0 range:NSMakeRange(0, attrLine.length)];
            for (NSTextCheckingResult *m in boldMatches.reverseObjectEnumerator) {
                NSString *inner = [attrLine.string substringWithRange:[m rangeAtIndex:1]];
                NSAttributedString *rep = [[NSAttributedString alloc]
                    initWithString:inner
                        attributes:@{
                            NSFontAttributeName : boldFont,
                            NSForegroundColorAttributeName : ink,
                            NSParagraphStyleAttributeName : para
                        }];
                [attrLine replaceCharactersInRange:m.range withAttributedString:rep];
            }
            // Inline `code`
            NSRegularExpression *codeRe =
                [NSRegularExpression regularExpressionWithPattern:@"`([^`]+)`" options:0 error:nil];
            NSArray<NSTextCheckingResult *> *codeMatches =
                [codeRe matchesInString:attrLine.string options:0 range:NSMakeRange(0, attrLine.length)];
            for (NSTextCheckingResult *m in codeMatches.reverseObjectEnumerator) {
                NSString *inner = [attrLine.string substringWithRange:[m rangeAtIndex:1]];
                NSAttributedString *rep = [[NSAttributedString alloc]
                    initWithString:inner
                        attributes:@{
                            NSFontAttributeName : monoFont,
                            NSForegroundColorAttributeName : ink,
                            NSBackgroundColorAttributeName : codeBg,
                            NSParagraphStyleAttributeName : para
                        }];
                [attrLine replaceCharactersInRange:m.range withAttributedString:rep];
            }
        }
        [out appendAttributedString:attrLine];
        if (idx + 1 < lines.count)
            [out appendAttributedString:[[NSAttributedString alloc] initWithString:@"\n"]];
    }
    return out;
}

static ZPanel *openNote(NSString *text, BOOL generated, ZPanel *capture) {
    NSSize noteSize = generated ? NSMakeSize(380, 260) : NSMakeSize(326, 216);
    NSRect frame = placementAvoiding((capture.screen ?: currentScreen()).visibleFrame, noteSize, capture);
    ZPanel *p = panel(ZNote, frame);
    ZSurface *view = [[ZSurface alloc] initWithFrame:(NSRect){NSZeroPoint, frame.size}];
    NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(12, 12, noteSize.width - 24, noteSize.height - 30)];
    scroll.hasVerticalScroller = YES;
    scroll.autohidesScrollers = YES;
    scroll.drawsBackground = NO;
    NSTextView *note = [[NSTextView alloc] initWithFrame:(NSRect){NSZeroPoint, scroll.contentSize}];
    note.verticallyResizable = YES;
    note.horizontallyResizable = NO;
    note.autoresizingMask = NSViewWidthSizable;
    note.textContainer.widthTracksTextView = YES;
    note.maxSize = NSMakeSize(CGFLOAT_MAX, CGFLOAT_MAX);
    note.textContainer.containerSize = NSMakeSize(noteSize.width - 24, CGFLOAT_MAX);
    note.font = [NSFont systemFontOfSize:14.5];
    note.textColor = ZInk();
    note.drawsBackground = NO;
    note.allowsUndo = YES;
    if (generated) {
        note.richText = YES;
        [note.textStorage setAttributedString:renderMarkdown(text)];
    } else {
        note.richText = NO;
        note.string = text;
    }
    p.note = note;
    p.original = generated ? nil : text;
    scroll.documentView = note;
    [view addSubview:scroll];
    p.contentView = view;
    if (capture) {
        // Keep keyboard shortcuts and any in-progress annotation with the capture.
        p.captureOwner = capture;
        p.level = capture.level + 1;
        [p orderFrontRegardless];
        [p updateBar];
    } else {
        present(p);
    }
    return p;
}
void ZOpenNote(NSString *text, ZPanel *capture) {
    openNote(text, YES, capture.isVisible ? capture : nil);
}
uint64_t zheye_create_pin(uint32_t kind, const uint8_t *bytes, size_t count) {
    @autoreleasepool {
        if (kind == 1) {
            NSImage *picture = [[NSImage alloc] initWithData:[NSData dataWithBytes:bytes length:count]];
            CGImageRef image = [picture CGImageForProposedRect:NULL context:nil hints:nil];
            return image ? openImage(image, ZImage, nil, NSZeroRect).pinID : 0;
        }
        NSString *str = [[NSString alloc] initWithBytes:bytes length:count encoding:NSUTF8StringEncoding];
        if (!str.length)
            return 0;
        if (kind == 0)
            return openNote(str, NO, nil).pinID;
        NSRect frame = placement(currentScreen().visibleFrame, NSMakeSize(76, 76));
        ZPanel *p = panel(ZFile, frame);
        p.file = [NSURL fileURLWithPath:str];
        p.opaque = NO;
        p.backgroundColor = NSColor.clearColor;
        ZSurface *icon = [[ZSurface alloc] initWithFrame:(NSRect){NSZeroPoint, frame.size}];
        icon.icon = [NSWorkspace.sharedWorkspace iconForFile:str];
        icon.toolTip = str.lastPathComponent;
        p.contentView = icon;
        present(p);
        return p.pinID;
    }
}
void zheye_capture_history(bool enabled) { saveCapture = enabled; }
void zheye_dismiss_capture(void) {
    BOOL dismissed = NO;
    for (ZPanel *p in pins.allValues)
        if (p.mode == ZScreen) {
            [p.bar orderOut:nil];
            [p orderOut:nil];
            [p close];
            dismissed = YES;
        }
    if (dismissed)
        [CATransaction flush];
    ZStopScroll();
}
bool zheye_has_open_capture(void) {
    for (ZPanel *p in pins.allValues)
        if (p.mode == ZScreen && p.isVisible)
            return true;
    return false;
}
bool zheye_should_record(void) { return saveCapture; }

void ZPinLong(CGImageRef image, NSScreen *screen, NSRect anchor) {
    NSRect work = screen.visibleFrame;
    CGFloat w = CGImageGetWidth(image), h = CGImageGetHeight(image);
    CGFloat scale = MIN(anchor.size.width / w, work.size.height * .85 / h);
    NSRect r = NSMakeRect(NSMaxX(anchor) - w * scale, MAX(NSMinY(work), NSMaxY(anchor) - h * scale), w * scale,
                          h * scale);
    pulse(openImage(image, ZImage, screen, r));
}
