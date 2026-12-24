#import "ui.h"
#import <ImageIO/ImageIO.h>
#import <Security/Security.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

static NSString *endpoint, *model, *visionModel, *apiKey;
static NSArray<NSString *> *prompts;
static bool useMessages;
static bool ocrBeforeAI;
void zheye_set_ocr_before_ai(bool enabled) { ocrBeforeAI = enabled; }
static NSDictionary *parameters[2];
static NSTimeInterval timeouts[2];
static ZUsageCallback usageCallback;
void zheye_set_usage_callback(ZUsageCallback callback) { usageCallback = callback; }

static int64_t tokenCount(id object, NSString *field) {
    id n = [object isKindOfClass:NSDictionary.class] ? object[field] : nil;
    if (![n isKindOfClass:NSNumber.class] || CFGetTypeID((__bridge CFTypeRef)n) == CFBooleanGetTypeID())
        return -1;
    double value = [n doubleValue];
    return value >= 0 && value <= INT32_MAX && value == floor(value) ? (int64_t)value : -1;
}

static void reportUsage(id json, BOOL messages, NSString *modelID, NSInteger task, BOOL limited, int64_t durationMs) {
    if (!usageCallback)
        return;
    id usage = [json isKindOfClass:NSDictionary.class] ? json[@"usage"] : nil;
    if (![usage isKindOfClass:NSDictionary.class])
        usage = nil;
    ZUsage row = {
        .model = modelID.UTF8String, .task = (int32_t)task, .limited = limited,
        .input = tokenCount(usage, messages ? @"input_tokens" : @"prompt_tokens"),
        .output = tokenCount(usage, messages ? @"output_tokens" : @"completion_tokens"),
        .total = tokenCount(usage, @"total_tokens"),
        .cacheRead = -1, .cacheWrite = -1, .reasoning = -1, .durationMs = durationMs
    };
    if (messages) {
        row.cacheRead = tokenCount(usage, @"cache_read_input_tokens");
        row.cacheWrite = tokenCount(usage, @"cache_creation_input_tokens");
        if (row.input >= 0)
            row.input += MAX(row.cacheRead, 0) + MAX(row.cacheWrite, 0);
        row.reasoning = tokenCount(usage, @"thinking_tokens");
    } else {
        // Chat Completions includes cached input and reasoning output in its two parent counts.
        row.cacheRead = tokenCount(usage[@"prompt_tokens_details"], @"cached_tokens");
        row.reasoning = tokenCount(usage[@"completion_tokens_details"], @"reasoning_tokens");
    }
    if (row.total < 0 && row.input >= 0 && row.output >= 0)
        row.total = row.input + row.output;
    usageCallback(&row);
}

static NSDictionary *requestOptions(ZGeneration options, BOOL messages) {
    NSMutableDictionary *fields = [NSMutableDictionary dictionary];
    if (options.maxTokens)
        fields[@"max_tokens"] = @(options.maxTokens);
    if (options.temperature >= 0)
        fields[@"temperature"] = @(options.temperature / 100.);
    if (options.topP >= 0)
        fields[@"top_p"] = @(options.topP / 100.);
    NSString *mode = options.thinking ? @(options.thinking) : @"default";
    if (![mode isEqual:@"default"]) {
        if (messages) {
            BOOL toggle = [mode isEqual:@"disabled"] || [mode isEqual:@"adaptive"];
            fields[@"thinking"] = @{@"type": toggle ? mode : @"adaptive"};
            if (!toggle)
                fields[@"output_config"] = @{@"effort": mode};
        } else {
            fields[@"reasoning_effort"] = mode;
        }
    }
    return fields.copy;
}

static NSURL *requestURL(NSURL *base, BOOL messages) {
    if (!messages)
        return [base.path hasSuffix:@"/chat/completions"] ? base : [base URLByAppendingPathComponent:@"chat/completions"];
    if ([base.path hasSuffix:@"/v1/messages"])
        return base;
    return [base URLByAppendingPathComponent:[base.path hasSuffix:@"/v1"] ? @"messages" : @"v1/messages"];
}

static NSString *replyText(id json, BOOL messages, BOOL *limited) {
    if (![json isKindOfClass:NSDictionary.class])
        return nil;
    if (messages) {
        *limited = [json[@"stop_reason"] isEqual:@"max_tokens"];
        id blocks = json[@"content"];
        if (![blocks isKindOfClass:NSArray.class])
            return nil;
        NSMutableArray *text = [NSMutableArray array];
        for (id block in blocks) {
            if ([block isKindOfClass:NSDictionary.class] && [block[@"type"] isEqual:@"text"] &&
                [block[@"text"] isKindOfClass:NSString.class] && [block[@"text"] length])
                [text addObject:block[@"text"]];
        }
        return [text componentsJoinedByString:@"\n"];
    }
    id choices = json[@"choices"];
    id item = [choices isKindOfClass:NSArray.class] ? [choices firstObject] : nil;
    if (![item isKindOfClass:NSDictionary.class])
        return nil;
    *limited = [item[@"finish_reason"] isEqual:@"length"];
    id msg = item[@"message"];
    id result = [msg isKindOfClass:NSDictionary.class] ? msg[@"content"] : nil;
    return [result isKindOfClass:NSString.class] ? result : nil;
}
// Called only by the explicit legacy import button. Normal configuration and requests
// never access the Keychain, and importing leaves the original item intact.
int32_t zheye_import_legacy_key(const char *account, uint8_t *buffer, size_t capacity) {
    NSDictionary *query = @{
        (__bridge id)kSecClass : (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService : @"io.zheye.desktop.chat",
        (__bridge id)kSecAttrAccount : @(account),
        (__bridge id)kSecReturnData : @YES
    };
    CFTypeRef value = NULL;
    OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &value);
    if (status == errSecItemNotFound)
        return 0;
    if (status != errSecSuccess)
        return -1;
    NSData *bytes = CFBridgingRelease(value);
    if (bytes.length > capacity || !bytes.length)
        return -1;
    [bytes getBytes:buffer length:bytes.length];
    return (int32_t)bytes.length;
}

void zheye_ai_config(const ZAIConfig *config, const char *key) {
    endpoint = @(config->endpoint);
    apiKey = @(key);
    model = @(config->model);
    visionModel = @(config->visionModel);
    useMessages = config->messages;
    for (int i = 0; i < 2; i++) {
        parameters[i] = requestOptions(config->generation[i], useMessages);
        timeouts[i] = config->generation[i].timeoutSecs ?: 45;
    }
    NSMutableArray *values = [NSMutableArray array];
    for (NSInteger op = ZTranslate; op <= ZVisionExtract; op++)
        [values addObject:@(config->prompts[op - 1])];
    prompts = values.copy;
}

// Rasterize just the selected pixels, dropping metadata and hidden color under transparency.
// Keep PNG for sharp text, falling back to JPEG for large photographic images.
static NSDictionary *imagePart(CGImageRef source, BOOL messages) {
    double w = CGImageGetWidth(source), h = CGImageGetHeight(source);
    if (w < 1 || h < 1)
        return nil;
    // Cap long edge at 2048px to avoid sending redundant Retina pixels to vision models.
    double scale = MIN(1., MIN(2048. / MAX(w, h), sqrt(4000000. / (w * h))));
    size_t width = MAX(1, round(w * scale)), height = MAX(1, round(h * scale));
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef ctx = CGBitmapContextCreate(NULL, width, height, 8, 0, rgb, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGColorSpaceRelease(rgb);
    if (!ctx)
        return nil;
    CGRect rect = CGRectMake(0, 0, width, height);
    CGContextSetRGBFillColor(ctx, 1, 1, 1, 1);
    CGContextFillRect(ctx, rect);
    CGContextSetInterpolationQuality(ctx, kCGInterpolationHigh);
    CGContextDrawImage(ctx, rect, source);
    CGImageRef image = CGBitmapContextCreateImage(ctx);
    CGContextRelease(ctx);
    if (!image)
        return nil;
    NSDictionary *part = nil;
    for (UTType *type in @[ UTTypePNG, UTTypeJPEG ]) {
        NSMutableData *bytes = [NSMutableData data];
        CGImageDestinationRef dst = CGImageDestinationCreateWithData(
            (__bridge CFMutableDataRef)bytes, (__bridge CFStringRef)type.identifier, 1, NULL);
        if (!dst)
            continue;
        NSDictionary *options = [type isEqual:UTTypeJPEG]
            ? @{(__bridge id)kCGImageDestinationLossyCompressionQuality : @0.88} : nil;
        CGImageDestinationAddImage(dst, image, (__bridge CFDictionaryRef)options);
        BOOL ok = CGImageDestinationFinalize(dst);
        CFRelease(dst);
        // Keep lossless PNG for small crisp screenshots (<= 512 KB), otherwise compress as JPEG.
        size_t limit = [type isEqual:UTTypePNG] ? (512 * 1024) : (8 * 1024 * 1024);
        if (ok && bytes.length && bytes.length <= limit) {
            NSString *data = [bytes base64EncodedStringWithOptions:0];
            if (messages) {
                part = @{@"type": @"image", @"source": @{
                    @"type": @"base64", @"media_type": type.preferredMIMEType, @"data": data
                }};
            } else {
                NSString *url = [NSString stringWithFormat:@"data:%@;base64,%@", type.preferredMIMEType, data];
                part = @{@"type": @"image_url", @"image_url": @{@"url": url}};
            }
            break;
        }
    }
    CGImageRelease(image);
    return part;
}

@interface ZAssistant : NSObject <NSURLSessionTaskDelegate>
@property NSString *text, *base, *modelID, *prompt, *secret;
@property BOOL messages;
@property NSDictionary *options;
@property NSTimeInterval timeout;
@property NSInteger operation;
@property NSImage *picture;
@property NSPanel *progress;
@property NSPanel *errorNotice;
@property NSTextField *progressLabel;
@property NSString *progressStage;
@property NSTimer *progressTimer;
@property CFTimeInterval startedAt;
@property(weak) ZPanel *source, *capture;
@property NSRect crop;
@property NSUInteger revision;
@property(atomic) BOOL cancelled;
@property(atomic) NSURLSessionTask *task;
@end
@implementation ZAssistant
- (void)closeProgress {
    dispatch_async(dispatch_get_main_queue(), ^{
        [self.progressTimer invalidate];
        self.progressTimer = nil;
        [self.progress close];
        self.progress = nil;
        self.progressLabel = nil;
    });
}
- (void)tickProgress:(NSTimer *)timer {
    (void)timer;
    if (!self.progressLabel || !self.progressStage)
        return;
    double elapsed = CACurrentMediaTime() - self.startedAt;
    self.progressLabel.stringValue = [NSString stringWithFormat:@"%@ %.1fs", self.progressStage, elapsed];
}
- (void)cancel:(id)sender {
    self.cancelled = YES;
    [self.task cancel];
    [self closeProgress];
}
- (void)retry:(id)sender {
    (void)sender;
    [self.errorNotice close];
    self.errorNotice = nil;
    self.cancelled = NO;
    [self run:self.operation];
}
- (void)fail:(NSString *)error {
    [self closeProgress];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (self.cancelled)
            return;
        ZPanel *capture = self.capture;
        if (!capture.isVisible) {
            ZFail(error);
            return;
        }
        [self.errorNotice close];
        NSTextField *label = [NSTextField wrappingLabelWithString:error];
        NSRect work = capture.screen.visibleFrame;
        CGFloat width = MIN(420, work.size.width - 120);
        CGFloat height = MAX(22, ceil([label.cell cellSizeForBounds:NSMakeRect(0, 0, width, CGFLOAT_MAX)].height));
        NSPanel *notice = ZPlate(NSMakeSize(width + 92, height + 20));
        notice.level = capture.level + 2;
        label.frame = NSMakeRect(14, 10, width, height);
        label.alignment = NSTextAlignmentLeft;
        [notice.contentView addSubview:label];
        NSButton *retry = [[NSButton alloc] initWithFrame:NSMakeRect(width + 22, (height + 20 - 26) / 2, 58, 26)];
        retry.title = @"重试";
        retry.font = [NSFont systemFontOfSize:12.5 weight:NSFontWeightMedium];
        retry.bordered = NO;
        retry.wantsLayer = YES;
        retry.layer.cornerRadius = 6;
        retry.layer.backgroundColor = ZSelected().CGColor;
        retry.contentTintColor = ZAccent();
        retry.target = self;
        retry.action = @selector(retry:);
        [notice.contentView addSubview:retry];
        self.errorNotice = notice;
        [notice setFrameOrigin:NSMakePoint(NSMidX(work) - (width + 92) / 2, NSMaxY(work) - height - 48)];
        [notice orderFrontRegardless];
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 8 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
            if (self.errorNotice == notice) {
                [notice close];
                self.errorNotice = nil;
            }
        });
    });
}
- (void)needsConfiguration {
    if (self.capture)
        [self fail:@"请在「偏好设置 → AI」中配置接口和对应的模型。"];
    else {
        [self closeProgress];
        ZSend(ZSettings, 0, nil);
    }
}
- (void)deliver:(NSString *)text {
    [self closeProgress];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (self.cancelled)
            return;
        if (self.operation == ZVisionTranslate && !NSIsEmptyRect(self.crop)) {
            ZPanel *source = self.source;
            ZCanvas *canvas = source.canvas;
            ZTranslation *overlay = [ZTranslation parse:text size:self.crop.size scale:canvas ? canvas.scale : 1];
            if (source.isVisible && canvas.revision == self.revision && NSEqualRects(canvas.selection, self.crop)
                && !canvas.field && overlay.count) {
                canvas.translation = overlay;
                canvas.translated = YES;
                canvas.needsDisplay = YES;
                [source updateBar];
            } else {
                ZOpenNote(overlay.text, self.capture);
            }
        } else {
            ZOpenNote(text, self.capture);
        }
    });
}
- (void)URLSession:(NSURLSession *)session
                          task:(NSURLSessionTask *)task
    willPerformHTTPRedirection:(NSHTTPURLResponse *)response
                    newRequest:(NSURLRequest *)request
             completionHandler:(void (^)(NSURLRequest *))completionHandler {
    completionHandler(nil);
}
- (void)sendContent:(id)content {
    if (self.cancelled)
        return;
    NSURL *base = [NSURL URLWithString:_base];
    BOOL local = [@[ @"localhost", @"127.0.0.1", @"::1", @"[::1]" ] containsObject:base.host.lowercaseString];
    if (!base.host.length ||
        !([base.scheme.lowercaseString isEqual:@"https"] ||
          (local && [base.scheme.lowercaseString isEqual:@"http"])) ||
        base.user || base.password || base.query || base.fragment || !_modelID.length) {
        [self needsConfiguration];
        return;
    }
    NSURL *url = requestURL(base, _messages);
    NSMutableURLRequest *request = [NSMutableURLRequest requestWithURL:url];
    request.HTTPMethod = @"POST";
    request.timeoutInterval = _timeout;
    [request setValue:@"application/json" forHTTPHeaderField:@"Content-Type"];
    if (_secret.length)
        [request setValue:[@"Bearer " stringByAppendingString:_secret] forHTTPHeaderField:@"Authorization"];
    NSMutableDictionary *body = [_options mutableCopy];
    body[@"model"] = _modelID;
    NSDictionary *user = @{@"role": @"user", @"content": content};
    if (_messages) {
        body[@"system"] = _prompt;
        body[@"messages"] = @[user];
    } else {
        if ([base.host.lowercaseString isEqual:@"api.openai.com"] && body[@"max_tokens"]) {
            body[@"max_completion_tokens"] = body[@"max_tokens"];
            [body removeObjectForKey:@"max_tokens"];
        }
        body[@"messages"] = @[@{@"role": @"system", @"content": _prompt}, user];
    }
    request.HTTPBody = [NSJSONSerialization dataWithJSONObject:body options:0 error:nil];
    BOOL sentImage = [content isKindOfClass:NSArray.class];
    static NSURLSession *sharedClient;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        NSURLSessionConfiguration *cfg = NSURLSessionConfiguration.ephemeralSessionConfiguration;
        cfg.HTTPMaximumConnectionsPerHost = 4;
        sharedClient = [NSURLSession sessionWithConfiguration:cfg delegate:self delegateQueue:nil];
    });
    CFTimeInterval started = CACurrentMediaTime();
    self.task = [sharedClient
        dataTaskWithRequest:request
          completionHandler:^(NSData *bytes, NSURLResponse *response, NSError *err) {
              self.task = nil;
              if (getenv("ZHEYE_TIMING"))
                  fprintf(stderr, "AI %s request %.1f ms\n", sentImage ? "image" : "text",
                          (CACurrentMediaTime() - started) * 1000);
              NSInteger code = [(NSHTTPURLResponse *)response statusCode];
              id json = bytes.length ? [NSJSONSerialization JSONObjectWithData:bytes options:0 error:nil] : nil;
              BOOL limited = NO;
              NSString *result = replyText(json, self.messages, &limited);
              if ((code >= 200 && code < 300) ||
                  ([json isKindOfClass:NSDictionary.class] && [json[@"usage"] isKindOfClass:NSDictionary.class]))
                  reportUsage(json, self.messages, self.modelID, self.operation, limited,
                              (int64_t)llround((CACurrentMediaTime() - started) * 1000));
              if (self.cancelled)
                  return;
              if (!err && (code == 400 || code == 415 || code == 422) && sentImage) {
                  [self fail:[NSString stringWithFormat:@"图片请求失败（%ld），请检查多模态模型及其参数。", (long)code]];
                  return;
              }
              if (err || code < 200 || code >= 300 || !bytes.length) {
                  [self fail:err ? err.localizedDescription
                                 : [NSString stringWithFormat:@"AI 请求失败（%ld），请检查接口、模型与密钥。",
                                                              (long)code]];
                  return;
              }
              if (limited) {
                  [self fail:@"达到输出上限，结果不完整。请提高最大输出或降低思考深度。"];
                  return;
              }
              if (!result.length) {
                  [self fail:@"接口没有返回文字结果"];
                  return;
              }
              [self deliver:result];
          }];
    if (self.cancelled)
        [self.task cancel];
    else
        [self.task resume];
}
- (void)run:(NSInteger)op {
    if (op < ZTranslate || op > ZVisionSummarize)
        return;
    BOOL direct = op >= ZVisionOCR;
    ZPanel *source = self.source;
    self.capture = source.mode == ZScreen ? source : source.captureOwner;
    ZCanvas *canvas = source.canvas;
    BOOL hasImage = self.picture || canvas;
    if (direct != hasImage) {
        [self fail:@"图片任务需要多模态模型和图片输入。"];
        return;
    }
    self.base = endpoint;
    self.secret = apiKey;
    self.operation = op;
    self.modelID = direct ? visionModel : model;
    self.messages = useMessages;
    self.options = parameters[direct ? 1 : 0];
    self.timeout = timeouts[direct ? 1 : 0];
    if (!self.base.length || !self.modelID.length) {
        [self needsConfiguration];
        return;
    }
    NSInteger task = op == ZVisionTranslate ? ZTranslate : op == ZVisionSummarize ? ZSummarize : op;
    self.prompt = prompts[task - 1];
    if (canvas && op == ZVisionTranslate) {
        self.crop = canvas.selection;
        self.revision = ++canvas.revision;
        self.prompt = [self.prompt stringByAppendingString:
            @"\n为在原图排版，只返回 JSON 对象，格式为 {\"blocks\":[{\"box\":[x,y,w,h],\"text\":\"译文\"}]}。"
             "按阅读顺序每个段落一个框。左上角为原点，横坐标、纵坐标、宽、高各自按图像宽高缩放到 0 至 1000。"
             "框覆盖原文字，互不重叠。text 只放译文，没有可翻译文字时返回简短说明。"];
    }
    self.progress = ZPlate(NSMakeSize(260, 42));
    NSView *content = self.progress.contentView;
    NSProgressIndicator *spinner = [[NSProgressIndicator alloc] initWithFrame:NSMakeRect(12, 12, 18, 18)];
    spinner.style = NSProgressIndicatorStyleSpinning;
    [content addSubview:spinner];
    [spinner startAnimation:nil];
    NSString *stage = @[
        @"正在翻译…", @"正在提取信息…", @"正在总结…",
        @"AI 正在识别图片…", @"AI 正在提取图片信息…", @"AI 正在翻译图片…", @"AI 正在总结图片…"
    ][op - 1];
    self.progressStage = stage;
    self.startedAt = CACurrentMediaTime();
    NSTextField *label = [NSTextField labelWithString:stage];
    label.frame = NSMakeRect(40, 11, 180, 20);
    label.font = [NSFont monospacedDigitSystemFontOfSize:13 weight:NSFontWeightRegular];
    [content addSubview:label];
    self.progressLabel = label;
    self.progressTimer = [NSTimer scheduledTimerWithTimeInterval:0.1
                                                          target:self
                                                        selector:@selector(tickProgress:)
                                                        userInfo:nil
                                                         repeats:YES];
    ZButton(content, 223, @"xmark", @"取消", self, @selector(cancel:));
    NSRect work = (source.screen ?: NSScreen.mainScreen).visibleFrame;
    if (self.capture)
        self.progress.level = self.capture.level + 2;
    [self.progress setFrameOrigin:NSMakePoint(NSMidX(work) - 130, NSMaxY(work) - 68)];
    [self.progress orderFrontRegardless];
    CGImageRef image = NULL;
    if (self.picture)
        image = CGImageRetain([self.picture CGImageForProposedRect:NULL context:nil hints:nil]);
    else if (canvas)
        image = [canvas renderSource];
    if (hasImage && !image) {
        [self fail:@"无法读取图片"];
        return;
    }
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        @autoreleasepool {
            if (direct) {
                if (ocrBeforeAI && op != ZVisionTranslate && model.length) {
                    NSString *recognized = self.cancelled ? nil : ZRecognizeText(image);
                    if (recognized.length) {
                        CGImageRelease(image);
                        self.modelID = model;
                        self.options = parameters[0];
                        self.timeout = timeouts[0];
                        if (op == ZVisionOCR) {
                            [self deliver:recognized];
                            return;
                        }
                        [self sendContent:recognized];
                        return;
                    }
                }
                NSDictionary *part = self.cancelled ? nil : imagePart(image, self.messages);
                CGImageRelease(image);
                if (!part) {
                    [self fail:@"图片过大或无法编码，请缩小选区后重试。"];
                    return;
                }
                [self sendContent:@[
                    @{@"type" : @"text", @"text" : @"请按要求处理这张图片。"},
                    part
                ]];
                return;
            }
            if (self.text.length)
                [self sendContent:self.text];
            else
                [self fail:@"没有可处理的文字"];
        }
    });
}
- (void)pick:(NSMenuItem *)item {
    self.operation = item.tag;
}
@end

void ZActions(ZPanel *source, NSString *text, CGImageRef image, NSInteger op) {
    __attribute__((objc_precise_lifetime)) ZAssistant *action = [ZAssistant new];
    // AppKit can detach a toolbar when it is ordered out during a focus change.
    action.source = source;
    action.text = [text copy];
    if (image)
        action.picture = [[NSImage alloc] initWithCGImage:image size:NSZeroSize];
    if (op >= 0) {
        [action run:op];
        return;
    }
    NSMenu *menu = [NSMenu new];
    NSView *anchor = source.bar.contentView;
    BOOL hasImage = image || action.source.canvas;
    NSArray *labels = @[ @"翻译", @"提取信息", @"总结", @"识别文字", @"提取信息", @"翻译", @"总结" ];
    NSArray *ops = hasImage ? @[ @(ZVisionOCR), @(ZVisionTranslate), @(ZVisionExtract), @(ZVisionSummarize) ]
                            : @[ @(ZTranslate), @(ZExtract), @(ZSummarize) ];
    for (NSNumber *operation in ops) {
        NSInteger i = operation.integerValue;
        NSMenuItem *item = [menu addItemWithTitle:labels[i - 1] action:@selector(pick:) keyEquivalent:@""];
        item.target = action;
        item.tag = i;
    }
    // Finish menu tracking before even a loopback response can open a window.
    action.operation = -1;
    [menu popUpMenuPositioningItem:nil atLocation:[anchor.window mouseLocationOutsideOfEventStream] inView:anchor];
    ZPanel *owner = action.source;
    if (!owner.isVisible)
        return;
    if (owner.mode == ZScreen)
        [owner makeKeyWindow];
    if (action.operation >= 0)
        [action run:action.operation];
}
void zheye_ai_action(const uint8_t *bytes, size_t len, bool isImage, int op) {
    NSData *data = [NSData dataWithBytes:bytes length:len];
    if (isImage) {
        NSImage *image = [[NSImage alloc] initWithData:data];
        CGImageRef pixels = [image CGImageForProposedRect:NULL context:nil hints:nil];
        if (pixels)
            ZActions(nil, nil, pixels, op);
        else
            ZFail(@"无法读取图片");
    } else
        ZActions(nil, [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding], NULL, op);
}
