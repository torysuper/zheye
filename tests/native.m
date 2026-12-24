// Run on the macOS desktop with tests/native.sh. Only synthetic pixels and
// note text are used. No system clipboard reads, writes or file-open actions.
#import "pin.m"
#import "canvas.m"
#import "scroll.m"
#include <assert.h>

static uint32_t lastMessage;
static NSString *noteValue;
static NSString *catalog;
static uint64_t catalogTicket;
static void received(uint32_t kind, uint64_t key, const void *bytes, size_t size) {
    if (kind == ZFailure)
        fprintf(stderr, "failure: %.*s\n", (int)size, (const char *)bytes);
    lastMessage = kind;
    if (kind == ZModelList || kind == ZModelError) {
        catalog = [[NSString alloc] initWithBytes:bytes length:size encoding:NSUTF8StringEncoding];
        catalogTicket = key;
    }
    if (kind == ZNewNote || kind == ZCopyNote)
        noteValue = [[NSString alloc] initWithBytes:bytes length:size encoding:NSUTF8StringEncoding];
}
static void spin(double seconds) {
    NSDate *end = [NSDate dateWithTimeIntervalSinceNow:seconds];
    do {
        NSEvent *event = [NSApp nextEventMatchingMask:NSEventMaskAny
                                            untilDate:[NSDate dateWithTimeIntervalSinceNow:.005]
                                               inMode:NSDefaultRunLoopMode
                                              dequeue:YES];
        if (event)
            [NSApp sendEvent:event];
        [NSApp updateWindows];
    } while (end.timeIntervalSinceNow > 0);
}
static NSEvent *mouse(NSView *v, NSEventType type, NSPoint point) {
    return [NSEvent mouseEventWithType:type
                              location:[v convertPoint:point toView:nil]
                         modifierFlags:0
                             timestamp:0
                          windowNumber:v.window.windowNumber
                               context:nil
                           eventNumber:1
                            clickCount:1
                              pressure:1];
}
static void drag(NSView *v, CGFloat x, CGFloat y, CGFloat dx, CGFloat dy) {
    NSPoint a = NSMakePoint(x, y), b = NSMakePoint(x + dx, y + dy);
    [v mouseDown:mouse(v, NSEventTypeLeftMouseDown, a)];
    [v mouseDragged:mouse(v, NSEventTypeLeftMouseDragged, b)];
    [v mouseUp:mouse(v, NSEventTypeLeftMouseUp, b)];
}
static void toolbar(ZPanel *p) {
    int buttons = 0;
    for (NSView *v in p.bar.contentView.subviews) {
        if (![v isKindOfClass:NSButton.class])
            continue;
        NSButton *button = (NSButton *)v;
        if (button.image == nil)
            fprintf(stderr, "missing icon %s\n", button.toolTip.UTF8String);
        assert(button.image);
        buttons++;
    }
    assert(buttons == 17 && p.bar.isVisible);
}
static NSBitmapImageRep *fixture(int w, int h) {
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
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) {
            uint8_t *pixel = rep.bitmapData + rep.bytesPerRow * y + x * 4;
            pixel[0] = (x / 12 + y / 12) % 2 ? 180 : 243;
            pixel[1] = y % 180;
            pixel[2] = x % 180;
            pixel[3] = 255;
        }
    return rep;
}
static void recordView(NSView *v, NSString *name) {
    [v displayIfNeeded];
    NSBitmapImageRep *rep = [v bitmapImageRepForCachingDisplayInRect:v.bounds];
    [v cacheDisplayInRect:v.bounds toBitmapImageRep:rep];
    NSString *path = [@"target/design-qa/interaction/" stringByAppendingString:name];
    [[rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:path atomically:YES];
}
static NSDictionary *candidate(NSScreen *screen, pid_t pid, NSRect r) {
    r = NSOffsetRect(r, NSMinX(screen.frame), NSMaxY(NSScreen.screens.firstObject.frame) - NSMaxY(screen.frame));
    return @{(__bridge id)kCGWindowOwnerPID:@(pid), (__bridge id)kCGWindowLayer:@0,
             (__bridge id)kCGWindowAlpha:@1,
             (__bridge id)kCGWindowBounds:CFBridgingRelease(CGRectCreateDictionaryRepresentation(r))};
}
static void tests(void) {
    ZTranslation *fallback = [ZTranslation parse:@"plain translation" size:NSMakeSize(300, 100) scale:1];
    assert(fallback.count == 1 && [fallback.text isEqual:@"plain translation"]);
    ZTranslation *invalid = [ZTranslation parse:@"{\"blocks\":[{\"box\":[999,0,80,23],\"text\":\"bad box\"}]}"
                                           size:NSMakeSize(300, 100) scale:1];
    assert(invalid.count == 1 && [invalid.text isEqual:@"bad box"]);
    ZTranslation *tiny = [ZTranslation parse:@"too small to read" size:NSMakeSize(20, 10) scale:1];
    assert(tiny.count == 0 && [tiny.text isEqual:@"too small to read"]);
    NSScreen *screen = NSScreen.mainScreen;
    NSSize size = screen.frame.size;
    NSBitmapImageRep *rep = fixture(size.width * 2, size.height * 2);
    ZPanel *preview = openImage(rep.CGImage, ZScreen, screen, NSZeroRect);
    NSRect first = NSMakeRect(100, 100, 340, 245), second = NSMakeRect(300, 145, 280, 300);
    NSArray *windows = @[candidate(screen, getpid(), screen.frame), candidate(screen, 10001, first),
                         candidate(screen, 10002, second), candidate(screen, 10003, NSMakeRect(-80, 60, 120, 60))];
    [preview recommendWindows:windows frontPID:10002];
    assert(NSEqualRects(preview.suggested, second) && NSIsEmptyRect(preview.canvas.selection));
    [preview sendEvent:mouse(preview.canvas, NSEventTypeMouseMoved, NSMakePoint(15, 70))];
    assert(NSEqualRects(preview.suggested, NSMakeRect(0, 60, 40, 60)));
    [preview sendEvent:mouse(preview.canvas, NSEventTypeMouseMoved, NSMakePoint(40, 520))];
    assert(NSIsEmptyRect(preview.suggested));
    NSPoint overlap = NSMakePoint(340, 200);
    [preview sendEvent:mouse(preview.canvas, NSEventTypeMouseMoved, overlap)];
    assert(NSEqualRects(preview.suggested, first));
    [preview sendEvent:mouse(preview.canvas, NSEventTypeLeftMouseDown, overlap)];
    [preview sendEvent:mouse(preview.canvas, NSEventTypeLeftMouseUp, overlap)];
    assert(NSEqualRects(preview.canvas.selection, NSMakeRect(200, 200, 680, 490)));
    assert(!preview.initialShade && !preview.canvas.hidden && preview.bar.isVisible);
    [preview close];
    ZPanel *shot = openImage(rep.CGImage, ZScreen, screen, NSZeroRect);
    spin(.08);
    ZCanvas *v = shot.canvas;
    assert(shot.initialShade && v.hidden);
    [shot recommendWindows:windows frontPID:10001];
    [shot sendEvent:mouse(v, NSEventTypeLeftMouseDown, NSMakePoint(120, 100))];
    [shot sendEvent:mouse(v, NSEventTypeLeftMouseDragged, NSMakePoint(660, 400))];
    [shot sendEvent:mouse(v, NSEventTypeLeftMouseUp, NSMakePoint(660, 400))];
    assert(!v.hidden && !shot.initialShade);
    assert(v.selection.size.width == 1080 && v.selection.size.height == 600);
    drag(v, 150, 160, 30, 20);
    NSRect region = [shot convertRectToScreen:[v convertRect:v.displaySelection toView:nil]];
    toolbar(shot);
    recordView(shot.bar.contentView, @"capture.png");
    [shot performTool:ZBox];
    drag(v, 190, 155, 145, 110);
    drag(v, 240, 155, 10, 10);
    ZMark *m = [[v valueForKey:@"marks"] lastObject];
    assert(m.a.x == 400 && m.a.y == 330);
    drag(v, 345, 275, 20, 20);
    m = [[v valueForKey:@"marks"] lastObject];
    assert(m.b.x == 730 && m.b.y == 590);
    [shot performTool:ZLine];
    drag(v, 250, 320, 130, 10);
    drag(v, 380, 330, 40, 20);
    m = [[v valueForKey:@"marks"] lastObject];
    assert(m.b.x == 840 && m.b.y == 700);
    [shot performTool:ZUndo];
    assert(v.canRedo);
    [shot performTool:ZRedo];
    assert(!v.canRedo);
    [shot performTool:ZText];
    [v mouseDown:mouse(v, NSEventTypeLeftMouseDown, NSMakePoint(410, 150))];
    assert(v.field && !v.field.drawsBackground && v.field.backgroundColor.alphaComponent == 0);
    v.field.string = @"折页 Aa";
    [v commitText];
    assert([[v valueForKey:@"marks"] count] == 3);
    [shot performTool:ZMarker];
    [v changeWeight:32];
    drag(v, 410, 200, 100, 0);
    [shot performTool:ZMosaic];
    [v changeWeight:38];
    drag(v, 410, 275, 110, 0);
    recordView(shot.bar.contentView, @"mosaic.png");
    for (NSView *item in shot.bar.contentView.subviews) {
        if ([item isKindOfClass:NSButton.class] && item.tag == ZPin) {
            [(NSButton *)item performClick:nil];
            break;
        }
    }
    spin(.08);
    assert(pins.count == 1);
    ZPanel *p = pins.allValues.firstObject;
    assert(NSEqualRects(region, p.frame));
    toolbar(p);
    recordView(p.bar.contentView, @"pin.png");
    if (getenv("ZHEYE_PIN_CHECK")) {
        printf("%ld\n", (long)p.windowNumber);
        fflush(stdout);
        spin(2.0);
    }
    assert(p.canvas.hasMarks && p.canvas.canUndo);
    CGImageRef rendered = [p.canvas render:YES];
    assert(CGImageGetWidth(rendered) == 1080 && CGImageGetHeight(rendered) == 600);
    NSBitmapImageRep *result = [[NSBitmapImageRep alloc] initWithCGImage:rendered];
    [[result representationUsingType:NSBitmapImageFileTypePNG
                          properties:@{}] writeToFile:@"target/design-qa/interaction/result.png"
                                           atomically:YES];
    CGImageRelease(rendered);
    assert([[result colorAtX:610 y:310] isEqual:[result colorAtX:611 y:311]]);
    [p performTool:ZMove];
    drag(p.canvas, 25, 30, 53, 12);
    assert(p.frame.origin.x == region.origin.x + 53);
    drag(p.canvas, 538, 160, 54, 0);
    assert(p.frame.size.width > region.size.width);
    rendered = [p.canvas render:YES];
    assert(CGImageGetWidth(rendered) == 1080);
    CGImageRelease(rendered);
    [p close];
    ZPanel *a = openImage(rep.CGImage, ZImage, screen, NSZeroRect);
    ZPanel *b = openImage(rep.CGImage, ZImage, screen, NSZeroRect);
    assert(!NSIntersectsRect(a.frame, b.frame));
    assert(NSMaxX(a.frame) == NSMaxX(screen.visibleFrame) - 14);
    assert(a.frame.size.width <= screen.visibleFrame.size.width * .29 + 1);
    [a close];
    [b close];
    ZPanel *note = openNote(@"original", NO, nil);
    [note performTool:ZCopy];
    assert(lastMessage == ZOriginal);
    note.note.string = @"新内容";
    [note performTool:ZSaveNote];
    assert(lastMessage == ZNewNote && [noteValue isEqual:@"新内容"]);
    assert([note.original isEqual:@"original"]);
    [note performTool:ZCopy];
    assert(lastMessage == ZCopyNote);
    recordView(note.bar.contentView, @"note.png");
    [note close];
    NSString *path = [NSBundle.mainBundle.executablePath copy];
    uint64_t id = zheye_create_pin(2, (const uint8_t *)path.UTF8String, strlen(path.UTF8String));
    ZPanel *file = pins[@(id)];
    assert(file.file && !file.bar);
    CGFloat x = file.frame.origin.x;
    drag(file.contentView, 14, 14, -28, 33);
    assert(file.frame.origin.x == x - 28);
    [file close];

    // Live Text / Vision OCR character-level selection, translucent highlight & Cmd+C / Esc regression test.
    int ow = 880, oh = 260;
    NSBitmapImageRep *ocrRep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                       pixelsWide:ow
                                                                       pixelsHigh:oh
                                                                    bitsPerSample:8
                                                                  samplesPerPixel:4
                                                                         hasAlpha:YES
                                                                         isPlanar:NO
                                                                   colorSpaceName:NSDeviceRGBColorSpace
                                                                      bytesPerRow:0
                                                                     bitsPerPixel:0];
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext *ocrCtx = [NSGraphicsContext graphicsContextWithBitmapImageRep:ocrRep];
    CGContextRef cg = ocrCtx.CGContext;
    CGContextTranslateCTM(cg, 0, oh);
    CGContextScaleCTM(cg, 1, -1);
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:cg flipped:YES];
    [NSColor.whiteColor setFill];
    NSRectFill(NSMakeRect(0, 0, ow, oh));
    NSDictionary *l1Attr = @{
        NSFontAttributeName : [NSFont systemFontOfSize:34 weight:NSFontWeightRegular],
        NSForegroundColorAttributeName : [NSColor colorWithSRGBRed:0.08 green:0.08 blue:0.09 alpha:1.0]
    };
    NSDictionary *l2Attr = @{
        NSFontAttributeName : [NSFont systemFontOfSize:28 weight:NSFontWeightRegular],
        NSForegroundColorAttributeName : [NSColor colorWithSRGBRed:0.15 green:0.16 blue:0.18 alpha:1.0]
    };
    [@"因为目前在 macOS 上没法直接编译" drawAtPoint:NSMakePoint(48, 56) withAttributes:l1Attr];
    [@"Windows 端的「移除 SaveNote 按钮」已完成" drawAtPoint:NSMakePoint(48, 132) withAttributes:l2Attr];
    [NSGraphicsContext restoreGraphicsState];

    ZPanel *ocrShot = openImage(ocrRep.CGImage, ZScreen, screen, NSZeroRect);
    [ocrShot beginSelection];
    ocrShot.canvas.selection = NSMakeRect(16, 24, ow - 32, oh - 48);
    CGImageRef croppedOCR = [ocrShot.canvas renderSource];
    NSArray<ZOCRBlock *> *ocrBlocks = ZRecognizeBlocks(croppedOCR);
    CGImageRelease(croppedOCR);
    assert(ocrBlocks.count >= 2);
    ZOCRBlock *firstLine = ocrBlocks[0];
    assert(firstLine.charRects.count == firstLine.charRanges.count && firstLine.charRects.count >= 14);
    assert(firstLine.charRects[0].rectValue.origin.x < firstLine.charRects[1].rectValue.origin.x);
    assert(firstLine.charRects[1].rectValue.origin.x < firstLine.charRects[2].rectValue.origin.x);
    ocrShot.canvas.ocrBlocks = ocrBlocks;
    ocrShot.canvas.ocrActive = YES;
    [ocrShot updateBar];

    // Drag across middle substring of Line 1: skip first char ('因') and last char ('译').
    CGFloat sc = ocrShot.canvas.scale;
    NSRect c1 = firstLine.charRects[1].rectValue;
    NSRect cLast = firstLine.charRects[firstLine.charRects.count - 2].rectValue;
    NSPoint pStart = NSMakePoint((ocrShot.canvas.selection.origin.x + NSMinX(c1) + 1.0) * sc,
                                 (ocrShot.canvas.selection.origin.y + NSMidY(c1)) * sc);
    NSPoint pEnd = NSMakePoint((ocrShot.canvas.selection.origin.x + NSMaxX(cLast) - 1.0) * sc,
                               (ocrShot.canvas.selection.origin.y + NSMidY(cLast)) * sc);
    drag(ocrShot.canvas, pStart.x, pStart.y, pEnd.x - pStart.x, pEnd.y - pStart.y);

    NSString *pickedSub = [ocrShot.canvas selectedOCRText];
    fprintf(stderr, "OCR partial selection: [%s]\n", pickedSub.UTF8String);
    assert([ocrShot.canvas selectedOCRCharCount] >= 10);
    assert(![pickedSub hasPrefix:@"因"] && ![pickedSub hasSuffix:@"译"]);
    assert([pickedSub hasPrefix:@"为目前在"] && [pickedSub hasSuffix:@"直接编"]);
    assert([pickedSub localizedCaseInsensitiveContainsString:@"macos"]);

    // Render true composite (base bitmap + ZCanvas Live Text overlay) for visual verification.
    NSBitmapImageRep *comp = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                     pixelsWide:ow
                                                                     pixelsHigh:oh
                                                                  bitsPerSample:8
                                                                samplesPerPixel:4
                                                                       hasAlpha:YES
                                                                       isPlanar:NO
                                                                 colorSpaceName:NSDeviceRGBColorSpace
                                                                    bytesPerRow:0
                                                                   bitsPerPixel:0];
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext *compG = [NSGraphicsContext graphicsContextWithBitmapImageRep:comp];
    CGContextRef ccg = compG.CGContext;
    CGContextTranslateCTM(ccg, 0, oh);
    CGContextScaleCTM(ccg, 1, -1);
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:ccg flipped:YES];
    [ocrShot.canvas.picture drawInRect:NSMakeRect(0, 0, ow, oh)
                              fromRect:NSZeroRect
                             operation:NSCompositingOperationCopy
                              fraction:1
                        respectFlipped:YES
                                 hints:nil];
    [ocrShot.canvas drawPixels:YES];
    [NSGraphicsContext restoreGraphicsState];
    [[comp representationUsingType:NSBitmapImageFileTypePNG properties:@{}]
        writeToFile:@"target/design-qa/interaction/ocr-selection.png"
         atomically:YES];
    recordView(ocrShot.bar.contentView, @"ocr-bar.png");

    // Verify unselected char 0 ('因') background stays pure white, while selected char 1 ('为')
    // background is light translucent blue (~RGB 200..245), keeping underlying glyphs crisp and dark.
    NSRect unpickedBox = NSOffsetRect(firstLine.charRects[0].rectValue,
                                      ocrShot.canvas.selection.origin.x,
                                      ocrShot.canvas.selection.origin.y);
    NSColor *whiteSample = [[comp colorAtX:(NSInteger)(NSMinX(unpickedBox) + 2) y:(NSInteger)(NSMinY(unpickedBox) + 1)]
        colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
    assert(whiteSample.redComponent > 0.94 && fabs(whiteSample.blueComponent - whiteSample.redComponent) < 0.03);
    NSRect sampleBox = NSOffsetRect(c1, ocrShot.canvas.selection.origin.x, ocrShot.canvas.selection.origin.y);
    NSColor *bgSample = [[comp colorAtX:(NSInteger)NSMidX(sampleBox) y:(NSInteger)(NSMinY(sampleBox) + 1)]
        colorUsingColorSpace:NSColorSpace.sRGBColorSpace];
    assert(bgSample.blueComponent > bgSample.redComponent + 0.08 && bgSample.redComponent > 0.70);

    // Press Cmd+C in OCR mode: MUST copy selected text (ZCopyNote), MUST NOT close capture or copy image!
    lastMessage = 0;
    noteValue = nil;
    NSEvent *cmdC = [NSEvent keyEventWithType:NSEventTypeKeyDown
                                     location:NSZeroPoint
                                modifierFlags:NSEventModifierFlagCommand
                                    timestamp:0
                                 windowNumber:ocrShot.windowNumber
                                      context:nil
                                   characters:@"c"
                  charactersIgnoringModifiers:@"c"
                                    isARepeat:NO
                                      keyCode:8];
    assert([ocrShot performKeyEquivalent:cmdC]);
    assert(ocrShot.isVisible && ocrShot.canvas.ocrActive);
    assert(lastMessage == ZCopyNote && [noteValue isEqualToString:pickedSub]);

    // Press Cmd+A then Cmd+C: selects all recognized lines and copies full text without closing.
    NSEvent *cmdA = [NSEvent keyEventWithType:NSEventTypeKeyDown
                                     location:NSZeroPoint
                                modifierFlags:NSEventModifierFlagCommand
                                    timestamp:0
                                 windowNumber:ocrShot.windowNumber
                                      context:nil
                                   characters:@"a"
                  charactersIgnoringModifiers:@"a"
                                    isARepeat:NO
                                      keyCode:0];
    assert([ocrShot performKeyEquivalent:cmdA]);
    assert([ocrShot performKeyEquivalent:cmdC]);
    assert(ocrShot.isVisible && [noteValue containsString:@"因为"] && [noteValue containsString:@"Windows"]);

    // First Esc exits OCR mode without closing screenshot; second Esc closes screenshot.
    NSEvent *esc = [NSEvent keyEventWithType:NSEventTypeKeyDown
                                    location:NSZeroPoint
                               modifierFlags:0
                                   timestamp:0
                                windowNumber:ocrShot.windowNumber
                                     context:nil
                                  characters:@"\x1b"
                 charactersIgnoringModifiers:@"\x1b"
                                   isARepeat:NO
                                     keyCode:53];
    [ocrShot sendEvent:esc];
    assert(!ocrShot.canvas.ocrActive && ocrShot.isVisible);
    [ocrShot sendEvent:esc];
    assert(!ocrShot.isVisible);

    puts("Passed: front window, hover, overlap, clipping, click, crop, drag, same toolbar, direct pin geometry, box/line edits, undo/redo, Chinese text, "
         "marker, mosaic, pixel export, placement, resize, note isolation, file pin, and Live Text OCR selection + Cmd+C.");
}
static ZPanel *waitForNote(NSString *expected, ZPanel *capture) {
    NSDate *start = [NSDate date];
    NSUInteger owners = capture ? 1 : 0;
    for (int i = 0; pins.count == owners && i < 120 && lastMessage != ZFailure; i++)
        spin(.05);
    fprintf(stderr, "Waited %.2fs for %s, notes: %lu\n", -start.timeIntervalSinceNow,
            expected.UTF8String, (unsigned long)(pins.count - owners));
    assert(pins.count == owners + 1);
    ZPanel *note = pins.allValues.firstObject == capture ? pins.allValues.lastObject : pins.allValues.firstObject;
    assert([note.note.string containsString:expected]);
    assert(![note.note.string containsString:@"ignored-block"]);
    if (capture) {
        // Allow AppKit to finish ordering the nonactivating panels.
        spin(.08);
        assert(capture.isVisible);
        assert(capture.isKeyWindow);
        assert(capture.bar.isVisible);
        assert(note.isVisible && note.captureOwner == capture && note.level > capture.level);
    }
    return note;
}
static void expectNote(NSString *expected) {
    [waitForNote(expected, nil) close];
}
// Select a real toolbar menu item without injecting system mouse or keyboard events.
static void chooseAction(ZPanel *capture, NSInteger op, NSString *title) {
    __block BOOL picked = NO;
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    id token = [center addObserverForName:NSMenuDidBeginTrackingNotification object:nil queue:nil
                              usingBlock:^(NSNotification *n) {
        NSMenu *menu = n.object;
        assert(menu.numberOfItems == 4 && ![menu itemWithTitle:@"识别文字（本机）"]);
        NSInteger index = [menu indexOfItemWithTitle:title];
        assert(index >= 0 && [menu itemAtIndex:index].tag == op);
        CFRunLoopPerformBlock(CFRunLoopGetCurrent(), (__bridge CFStringRef)NSEventTrackingRunLoopMode, ^{
            [menu performActionForItemAtIndex:index];
            picked = YES;
            [menu cancelTracking];
        });
    }];
    [capture performTool:ZAI];
    [center removeObserver:token];
    assert(picked && capture.isVisible);
}
static int usageCount;
static void receivedUsage(const ZUsage *row) {
    usageCount++;
    assert(row->task >= ZTranslate && row->task <= ZVisionSummarize);
    if (usageCount <= 7) {
        assert(row->input == -1 && row->output == -1 && row->total == -1);
    } else if (usageCount == 8) {
        assert(row->input == 110 && row->output == 50 && row->total == 160);
        assert(row->cacheRead == 90 && row->reasoning == 35);
    } else {
        assert(row->input == 50 && row->output == 100 && row->total == 150);
        assert(row->cacheRead == 30 && row->cacheWrite == 8 && row->reasoning == 80);
        assert(row->limited == (usageCount == 15));
        if (usageCount == 13 || usageCount == 14)
            assert(row->task == (usageCount == 13 ? ZVisionTranslate : ZVisionSummarize));
        if (usageCount == 10)
            assert(row->task == ZVisionExtract && strcmp(row->model, "MiniMax-M4") == 0);
    }
}
// tests/assistant.py supplies a temporary loopback endpoint and checks every request.
static void assistantTests(const char *base) {
    zheye_set_usage_callback(receivedUsage);
    assert([@(base) hasPrefix:@"http://127.0.0.1:"]);
    for (uint64_t i = 1; i <= 4; i++) {
        NSString *path = @[@"", @"/chat/completions", @"/messages", @"/denied", @"/redirect"][i];
        zheye_models(i, [@(base) stringByAppendingString:path].UTF8String, "fake-list-only", i == 2);
        for (int tick = 0; catalogTicket != i && tick < 100; tick++)
            spin(.03);
        assert(catalogTicket == i);
        if (i <= 2)
            assert(lastMessage == ZModelList && [catalog isEqual:@"model-a\nmodel-b"]);
        else
            assert(lastMessage == ZModelError && ![catalog containsString:@"fake-list-only"]);
    }
    ZAIConfig config = {
        .endpoint = base, .model = "text-model", .visionModel = "",
        .prompts = {"翻译", "文本提取", "总结", "识别\n保留换行", "图片提取"},
        .generation = {{.temperature=-1, .topP=-1}, {.temperature=-1, .topP=-1}}
    };
    zheye_ai_config(&config, "");
    NSBitmapImageRep *pixels = fixture(240, 100);
    ZActions(nil, nil, pixels.CGImage, ZVisionOCR);
    assert(lastMessage == ZSettings);
    for (int op = ZTranslate; op <= ZSummarize; op++) {
        ZActions(nil, @"测试文本", NULL, op);
        expectNote(@"model reply");
    }
    config.visionModel = "vision-model";
    zheye_ai_config(&config, "synthetic-test-key");
    // The synthetic pattern has no letters. A local OCR dependency would fail here.
    CGImageRef crop = CGImageCreateWithImageInRect(pixels.CGImage, CGRectMake(10, 10, 120, 60));
    ZActions(nil, nil, crop, ZVisionOCR);
    CGImageRelease(crop);
    expectNote(@"model reply");
    NSData *data = [pixels representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    zheye_ai_action(data.bytes, data.length, true, ZVisionExtract);
    expectNote(@"model reply");
    zheye_ai_action(data.bytes, data.length, true, ZVisionTranslate);
    expectNote(@"model reply");
    zheye_ai_action(data.bytes, data.length, true, ZVisionSummarize);
    expectNote(@"model reply");
    config.generation[0] = (ZGeneration){"low", 4096, 60, 0, 80};
    zheye_ai_config(&config, "");
    ZActions(nil, @"chat settings", NULL, ZTranslate);
    expectNote(@"model reply");

    config.messages = true;
    config.model = "MiniMax-M3";
    config.visionModel = "MiniMax-M4";
    config.generation[0] = (ZGeneration){"disabled", 4096, 60, -1, -1};
    config.generation[1] = (ZGeneration){"high", 8192, 120, -1, -1};
    zheye_ai_config(&config, "");
    ZActions(nil, @"text settings", NULL, ZTranslate);
    expectNote(@"first\nsecond");
    NSURL *api = [[[NSURL URLWithString:@(base)] URLByDeletingLastPathComponent]
                  URLByAppendingPathComponent:@"anthropic"];
    __attribute__((objc_precise_lifetime)) NSString *root = api.absoluteString;
    config.endpoint = root.UTF8String;
    zheye_ai_config(&config, "");
    zheye_ai_action(data.bytes, data.length, true, ZVisionExtract);
    expectNote(@"first\nsecond");
    config.generation[0] = (ZGeneration){"adaptive", 0, 45, -1, -1};
    zheye_ai_config(&config, "");
    ZActions(nil, @"adaptive", NULL, ZExtract);
    expectNote(@"first\nsecond");
    config.generation[0] = (ZGeneration){"default", 0, 45, -1, -1};
    zheye_ai_config(&config, "");
    ZActions(nil, @"defaults", NULL, ZSummarize);
    expectNote(@"first\nsecond");
    NSSize screen = NSScreen.mainScreen.frame.size;
    ZPanel *shot = openImage(fixture(screen.width, screen.height).CGImage, ZScreen, NSScreen.mainScreen, NSZeroRect);
    [shot beginSelection];
    NSRect selected = NSMakeRect(120, 100, 340, 150);
    shot.canvas.selection = selected;
    [shot updateBar];
    spin(.1);
    [shot performTool:ZLine];
    drag(shot.canvas, 200, 180, 50, 15);
    chooseAction(shot, ZVisionTranslate, @"翻译");
    for (int tick = 0; !shot.canvas.translated && tick < 100; tick++)
        spin(.04);
    assert(shot.canvas.translated && shot.canvas.translation.count == 2 && pins.count == 1);
    assert(shot.bar.isVisible && shot.isKeyWindow);
    CGImageRef overlay = [shot.canvas render:YES], clean = [shot.canvas renderSource];
    NSData *shown = [[[NSBitmapImageRep alloc] initWithCGImage:overlay] representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    NSData *original = [[[NSBitmapImageRep alloc] initWithCGImage:clean] representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    assert(![shown isEqual:original]);
    CGImageRelease(overlay);
    CGImageRelease(clean);
    [shown writeToFile:@"target/design-qa/interaction/translated.png" atomically:YES];
    recordView(shot.bar.contentView, @"translation-bar.png");
    [shot compareTranslation:nil];
    assert(!shot.canvas.translated);
    [shot compareTranslation:nil];
    assert(shot.canvas.translated);
    [shot translationNote:nil];
    ZPanel *translation = waitForNote(@"第一段\n第二段", shot);
    [translation makeKeyAndOrderFront:nil];
    [translation makeFirstResponder:translation.note];
    spin(.06);
    assert(translation.bar.isVisible && shot.isVisible);
    [translation close];
    spin(.06);
    assert(shot.isKeyWindow && shot.bar.isVisible);
    assert(shot.canvas.hasMarks && NSEqualRects(shot.canvas.selection, selected));
    chooseAction(shot, ZVisionSummarize, @"总结");
    ZPanel *result = waitForNote(@"first\nsecond", shot);
    NSRect region = [shot convertRectToScreen:[shot.canvas convertRect:shot.canvas.displaySelection toView:nil]];
    assert(!NSIntersectsRect(result.frame, region) && !NSIntersectsRect(result.frame, shot.bar.frame));
    [shot performTool:ZUndo];
    assert(!shot.canvas.translation && !shot.canvas.translated);
    [shot close];
    assert(result.isVisible && result.level == NSFloatingWindowLevel && !result.captureOwner);
    [result close];
    ZActions(nil, @"limit", NULL, ZTranslate);
    for (int i = 0; i < 100 && lastMessage != ZFailure; i++)
        spin(.05);
    assert(lastMessage == ZFailure && pins.count == 0);
    assert(usageCount == 15);
    puts("Passed direct image and text tasks, capture focus, Chat Completions, Messages and output limits.");
}

int main(int argc, const char **argv) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        [NSApp finishLaunching];
        [NSApp activate];
        zheye_set_ui_callback(received);
        if (argc == 2)
            assistantTests(argv[1]);
        else
            tests();
    }
    return 0;
}
