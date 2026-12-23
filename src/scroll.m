#import "ui.h"
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <Carbon/Carbon.h>

extern void *zscroll_new(void);
extern void zscroll_free(void *);
extern int zscroll_push(void *, const uint8_t *, size_t, size_t, size_t);
extern const uint8_t *zscroll_render(void *, size_t, size_t *, size_t *, size_t *);

@interface ZScrollSession : NSObject <SCStreamOutput, SCStreamDelegate>
@property NSPanel *outline, *preview;
@property NSTextField *status;
@property NSImageView *image;
@property NSButton *pause;
@property SCStream *stream;
@property dispatch_queue_t queue;
@property void *document;
@property(atomic) BOOL stopped, paused;
@property NSRect anchor;
@property EventHotKeyRef escape;
@property EventHandlerRef handler;
@end
static ZScrollSession *session;

// Register only Escape, and only for the duration of continuous capture.
// The source app keeps focus and receives normal scrolling gestures.
static OSStatus escapePressed(EventHandlerCallRef next, EventRef event, void *context) {
    (void)context;
    EventHotKeyID key;
    if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL, sizeof(key), NULL, &key) ==
            noErr &&
        key.signature == 'ZhSc' && key.id == 1) {
        dispatch_async(dispatch_get_main_queue(), ^{
            ZStopScroll();
        });
        return noErr;
    }
    return CallNextEventHandler(next, event);
}
@implementation ZScrollSession
- (void)dealloc {
    if (_document)
        zscroll_free(_document);
}
- (CGImageRef)render:(size_t)width total:(size_t *)total CF_RETURNS_RETAINED {
    size_t w = 0, h = 0;
    const uint8_t *bytes = zscroll_render(_document, width, &w, &h, total);
    if (!bytes)
        return NULL;
    CFDataRef data = CFDataCreate(NULL, bytes, w * h * 4);
    CGDataProviderRef provider = CGDataProviderCreateWithCFData(data);
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGBitmapInfo info = (CGBitmapInfo)kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little;
    CGImageRef image =
        CGImageCreate(w, h, 8, 32, w * 4, space, info, provider, NULL, false, kCGRenderingIntentDefault);
    CGColorSpaceRelease(space);
    CGDataProviderRelease(provider);
    CFRelease(data);
    return image;
}
- (void)stop {
    if (self.stopped)
        return;
    if (_escape) {
        UnregisterEventHotKey(_escape);
        _escape = NULL;
    }
    if (_handler) {
        RemoveEventHandler(_handler);
        _handler = NULL;
    }
    self.stopped = YES;
    [_outline close];
    [_preview close];
    SCStream *stream = _stream;
    _stream = nil;
    [stream stopCaptureWithCompletionHandler:^(NSError *err) {
        (void)err;
    }];
    if (session == self)
        session = nil;
}
- (void)error:(NSString *)reason {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!self.stopped) {
            [self stop];
            ZFail(reason);
        }
    });
}
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    [self error:error.localizedDescription];
}
- (void)stream:(SCStream *)stream
    didOutputSampleBuffer:(CMSampleBufferRef)sample
                   ofType:(SCStreamOutputType)type {
    @autoreleasepool {
        if (self.stopped || self.paused || type != SCStreamOutputTypeScreen || !CMSampleBufferIsValid(sample))
            return;
        CFArrayRef attachments = CMSampleBufferGetSampleAttachmentsArray(sample, false);
        if (attachments && CFArrayGetCount(attachments)) {
            NSDictionary *info = (__bridge NSDictionary *)CFArrayGetValueAtIndex(attachments, 0);
            if ([info[SCStreamFrameInfoStatus] integerValue] != SCFrameStatusComplete)
                return;
        }
        CVPixelBufferRef buffer = CMSampleBufferGetImageBuffer(sample);
        if (!buffer || CVPixelBufferLockBaseAddress(buffer, kCVPixelBufferLock_ReadOnly))
            return;
        size_t width = CVPixelBufferGetWidth(buffer), height = CVPixelBufferGetHeight(buffer);
        int rc = zscroll_push(_document, CVPixelBufferGetBaseAddress(buffer), width, height,
                              CVPixelBufferGetBytesPerRow(buffer));
        CVPixelBufferUnlockBaseAddress(buffer, kCVPixelBufferLock_ReadOnly);
        if (rc == 0)
            return;
        if (rc < 0) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (self.stopped || self.paused)
                    return;
                self.status.stringValue = rc == -1   ? @"请往回滚动一点，重新对齐"
                                          : rc == -2 ? @"达到上限，请输出或缩小选区"
                                                     : @"画面尺寸变化，请重新框选";
                if (rc != -1)
                    self.paused = YES;
            });
            return;
        }
        size_t total;
        CGImageRef thumbnail = [self render:440 total:&total];
        if (!thumbnail)
            return;
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!self.stopped && !self.paused) {
                self.image.image = [[NSImage alloc] initWithCGImage:thumbnail size:NSZeroSize];
                self.status.stringValue = [NSString stringWithFormat:@"%zu × %zu  ·  回滚可缩短", width, total];
                for (NSView *v in self.preview.contentView.subviews)
                    if ([v isKindOfClass:NSButton.class])
                        ((NSButton *)v).enabled = YES;
            }
            CGImageRelease(thumbnail);
        });
    }
}
- (void)action:(NSButton *)sender {
    NSInteger index = sender.tag;
    if (index == 5) {
        [self stop];
        return;
    }
    if (index == 0) {
        self.paused = !self.paused;
        sender.image = [NSImage imageWithSystemSymbolName:self.paused ? @"play.fill" : @"pause.fill"
                                 accessibilityDescription:nil];
        sender.toolTip = self.paused ? @"继续" : @"暂停";
        _status.stringValue = self.paused ? @"已暂停" : @"继续滚动以延长截图";
        return;
    }
    self.paused = YES;
    for (NSView *v in _preview.contentView.subviews)
        if ([v isKindOfClass:NSButton.class])
            ((NSButton *)v).enabled = NO;
    dispatch_async(_queue, ^{
        size_t total = 0;
        CGImageRef image = [self render:0 total:&total];
        dispatch_async(dispatch_get_main_queue(), ^{
            if (!self.stopped && image) {
                NSScreen *s = self.preview.screen;
                [self stop];
                if (index == 1)
                    ZOpenImage(image, ZLong, s);
                else if (index == 2) {
                    ZPinLong(image, s, self.anchor);
                    extern bool zheye_should_record(void);
                    if (zheye_should_record())
                        ZOutput(image, ZShotHistory);
                } else
                    ZOutput(image, index == 3 ? ZShotSave : ZShotCopy);
            } else if (!image)
                [self error:@"未能生成长图"];
            if (image)
                CGImageRelease(image);
        });
    });
}
- (void)begin:(NSScreen *)screen region:(NSRect)rect {
    EventTypeSpec event = {kEventClassKeyboard, kEventHotKeyPressed};
    EventHotKeyID key = {'ZhSc', 1};
    if (InstallApplicationEventHandler(escapePressed, 1, &event, NULL, &_handler) == noErr) {
        RegisterEventHotKey(kVK_Escape, 0, key, GetApplicationEventTarget(), 0, &_escape);
    }
    _anchor = rect;
    _document = zscroll_new();
    _queue = dispatch_queue_create("io.zheye.scroll", DISPATCH_QUEUE_SERIAL);
    _outline = ZPlate(NSInsetRect(rect, -2, -2).size);
    _outline.contentView.layer.backgroundColor = NSColor.clearColor.CGColor;
    _outline.contentView.layer.borderWidth = 2;
    _outline.contentView.layer.borderColor = ZAccent().CGColor;
    _outline.contentView.layer.cornerRadius = 0;
    _outline.hasShadow = NO;
    _outline.ignoresMouseEvents = YES;
    [_outline setFrameOrigin:NSInsetRect(rect, -2, -2).origin];
    [_outline orderFront:nil];
    NSRect work = screen.visibleFrame;
    CGFloat x = NSMaxX(rect) + 10;
    if (x + 226 > NSMaxX(work))
        x = NSMinX(rect) - 236;
    if (x < NSMinX(work))
        x = NSMaxX(work) - 232;
    CGFloat h = MIN(work.size.height - 32, MAX(260, MIN(540, rect.size.height + 90)));
    _preview = ZPlate(NSMakeSize(226, h));
    [_preview
        setFrameOrigin:NSMakePoint(x, MAX(NSMinY(work) + 6, MIN(NSMaxY(work) - h - 6, NSMaxY(rect) - h)))];
    NSView *v = _preview.contentView;
    _image = [[NSImageView alloc] initWithFrame:NSMakeRect(8, 34, 210, h - 80)];
    _image.imageScaling = NSImageScaleProportionallyUpOrDown;
    [v addSubview:_image];
    _status = [NSTextField labelWithString:@"在选区内滚动以延长截图"];
    _status.frame = NSMakeRect(6, 9, 214, 18);
    _status.alignment = NSTextAlignmentCenter;
    _status.font = [NSFont systemFontOfSize:12];
    [v addSubview:_status];
    NSArray *symbols = @[ @"pause.fill", @"pencil", @"pin", @"arrow.down.to.line", @"doc.on.doc", @"xmark" ];
    NSArray *tips = @[ @"暂停", @"编辑长图", @"钉图", @"另存为", @"复制", @"取消" ];
    for (NSInteger i = 0; i < 6; i++) {
        NSButton *b = ZButton(v, 8 + i * 36, symbols[i], tips[i], self, @selector(action:));
        b.tag = i;
        b.enabled = i == 5;
        if (!i)
            _pause = b;
    }
    [_preview orderFront:nil];
    NSRect frame = screen.frame;
    ZFilter([screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue], ^(SCContentFilter *filter) {
        if (self.stopped)
            return;
        if (!filter) {
            [self error:@"无法获取滚动区域"];
            return;
        }
        SCStreamConfiguration *c = [SCStreamConfiguration new];
        c.sourceRect = CGRectMake(NSMinX(rect) - NSMinX(frame), NSMaxY(frame) - NSMaxY(rect), rect.size.width,
                                  rect.size.height);
        c.width = llround(rect.size.width * filter.pointPixelScale);
        c.height = llround(rect.size.height * filter.pointPixelScale);
        c.showsCursor = NO;
        c.pixelFormat = kCVPixelFormatType_32BGRA;
        c.minimumFrameInterval = CMTimeMake(1, 20);
        c.queueDepth = 3;
        SCStream *stream = [[SCStream alloc] initWithFilter:filter configuration:c delegate:self];
        NSError *error = nil;
        if (![stream addStreamOutput:self
                                type:SCStreamOutputTypeScreen
                  sampleHandlerQueue:self.queue
                               error:&error]) {
            [self error:error.localizedDescription];
            return;
        }
        self.stream = stream;
        [stream startCaptureWithCompletionHandler:^(NSError *err) {
            if (err)
                [self error:err.localizedDescription];
            if (self.stopped)
                [stream stopCaptureWithCompletionHandler:^(NSError *e) {
                    (void)e;
                }];
        }];
    });
}
@end

void ZStopScroll(void) { [session stop]; }
void ZBeginScroll(NSScreen *screen, NSRect region) {
    ZStopScroll();
    session = [ZScrollSession new];
    [session begin:screen region:region];
}
