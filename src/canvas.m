#import "ui.h"

// Coordinates stay in source pixels. Moving or resizing the panel only changes
// the view transform. Export never samples the on-screen thumbnail.
@interface ZMark : NSObject <NSCopying>
@property ZTool tool;
@property NSPoint a, b;
@property CGFloat width, tile;
@property NSColor *color;
@property NSString *text;
@property NSBezierPath *path;
@end
@implementation ZMark
- (id)copyWithZone:(NSZone *)zone {
    ZMark *m = [ZMark new];
    m.a = _a;
    m.b = _b;
    m.tool = _tool;
    m.width = _width;
    m.tile = _tile;
    m.color = _color;
    m.text = _text;
    m.path = [_path copy];
    return m;
}
@end

static NSRect span(NSPoint a, NSPoint b) {
    return NSMakeRect(MIN(a.x, b.x), MIN(a.y, b.y), fabs(a.x - b.x), fabs(a.y - b.y));
}
static NSPoint clampPoint(NSPoint p, NSRect rect) {
    return NSMakePoint(fmin(fmax(p.x, NSMinX(rect)), NSMaxX(rect)),
                       fmin(fmax(p.y, NSMinY(rect)), NSMaxY(rect)));
}
static CGFloat dist(NSPoint a, NSPoint b) { return hypot(b.x - a.x, b.y - a.y); }
static NSPoint offset(NSPoint p, CGFloat dx, CGFloat dy) { return NSMakePoint(p.x + dx, p.y + dy); }
static NSArray<NSValue *> *corners(NSRect r) {
    return @[
        [NSValue valueWithPoint:r.origin], [NSValue valueWithPoint:NSMakePoint(NSMaxX(r), NSMinY(r))],
        [NSValue valueWithPoint:NSMakePoint(NSMaxX(r), NSMaxY(r))],
        [NSValue valueWithPoint:NSMakePoint(NSMinX(r), NSMaxY(r))]
    ];
}
static NSArray<NSValue *> *handles(ZMark *m) {
    if (m.tool == ZBox)
        return corners(span(m.a, m.b));
    if (m.tool == ZArrow || m.tool == ZLine)
        return @[ [NSValue valueWithPoint:m.a], [NSValue valueWithPoint:m.b] ];
    return @[];
}
static NSDictionary *style(ZMark *m) {
    return @{
        NSFontAttributeName : [NSFont systemFontOfSize:m.width weight:NSFontWeightMedium],
        NSForegroundColorAttributeName : m.color
    };
}
static BOOL hit(ZMark *m, NSPoint p, CGFloat pad) {
    if (m.tool == ZText)
        return NSPointInRect(p, NSInsetRect((NSRect){m.a, [m.text sizeWithAttributes:style(m)]}, -pad, -pad));
    if (m.tool == ZBox) {
        NSRect r = span(m.a, m.b);
        return NSPointInRect(p, NSInsetRect(r, -pad, -pad)) &&
               (r.size.width <= 2 * pad || r.size.height <= 2 * pad ||
                !NSPointInRect(p, NSInsetRect(r, pad, pad)));
    }
    if (m.tool != ZArrow && m.tool != ZLine)
        return NO;
    CGFloat x = m.b.x - m.a.x, y = m.b.y - m.a.y;
    CGFloat t = ((p.x - m.a.x) * x + (p.y - m.a.y) * y) / MAX(0.01, x * x + y * y);
    t = MAX(0, MIN(1, t));
    return dist(p, offset(m.a, t * x, t * y)) <= pad;
}

typedef NS_ENUM(NSInteger, ZGesture) { Idle, WindowDrag, Crop, CropMove, Draw, Translate, Stretch };
@implementation ZCanvas {
    NSMutableArray<ZMark *> *_marks;
    NSMutableArray<NSArray *> *_past, *_future;
    NSMutableDictionary<NSNumber *, NSImage *> *_mosaics;
    ZMark *_active, *_before;
    NSRect _initial;
    NSPoint _start, _fixed;
    ZGesture _gesture;
    BOOL _changed;
}
- (instancetype)initWithFrame:(NSRect)frame {
    if ((self = [super initWithFrame:frame])) {
        _marks = [NSMutableArray array];
        _past = [NSMutableArray array];
        _future = [NSMutableArray array];
        _mosaics = [NSMutableDictionary dictionary];
        _ink = [NSColor colorWithSRGBRed:.9 green:.25 blue:.21 alpha:1];
        _highlight = NSColor.systemYellowColor;
        _lineWidth = 3;
        _markerWidth = 15;
        _mosaicWidth = 24;
        _tile = 10;
        _fontSize = 20;
    }
    return self;
}
- (ZPanel *)panel {
    return (ZPanel *)self.window;
}
- (BOOL)isFlipped {
    return YES;
}
- (BOOL)acceptsFirstMouse:(NSEvent *)e {
    return YES;
}
- (BOOL)acceptsFirstResponder {
    return YES;
}
- (CGFloat)scale {
    return self.bounds.size.width / _picture.size.width;
}
- (NSRect)displaySelection {
    CGFloat s = self.scale;
    return NSMakeRect(_selection.origin.x * s, _selection.origin.y * s, _selection.size.width * s,
                      _selection.size.height * s);
}
- (BOOL)canUndo {
    return _past.count > 0;
}
- (BOOL)canRedo {
    return _future.count > 0;
}
- (BOOL)hasMarks {
    return _marks.count > 0;
}
- (void)invalidateTranslation {
    _revision++;
    _translation = nil;
    _translated = NO;
}
- (void)checkpoint {
    [self invalidateTranslation];
    if (_past.count >= 80)
        [_past removeObjectAtIndex:0];
    [_past addObject:[_marks copy]];
    [_future removeAllObjects];
}
- (void)undo:(BOOL)redo {
    [self commitText];
    NSMutableArray *stack = redo ? _future : _past;
    if (!stack.count)
        return;
    [self invalidateTranslation];
    [(redo ? _past : _future) addObject:_marks];
    _marks = [stack.lastObject mutableCopy];
    [stack removeLastObject];
    _active = nil;
    _gesture = Idle;
    [self.panel updateBar];
    self.needsDisplay = YES;
}
- (void)removeSelected {
    if (_active && [_marks containsObject:_active]) {
        [self checkpoint];
        [_marks removeObject:_active];
        _active = nil;
        self.needsDisplay = YES;
        [self.panel updateBar];
    }
}
- (void)copyMarksTo:(ZCanvas *)target {
    NSPoint origin = _selection.origin;
    for (ZMark *mark in _marks) {
        ZMark *m = [mark copy];
        m.a = offset(m.a, -origin.x, -origin.y);
        m.b = offset(m.b, -origin.x, -origin.y);
        NSAffineTransform *t = [NSAffineTransform transform];
        [t translateXBy:-origin.x yBy:-origin.y];
        [m.path transformUsingAffineTransform:t];
        [target checkpoint];
        [target->_marks addObject:m];
    }
    target.ink = _ink;
    target.translation = _translation;
    target.translated = _translated;
    target.highlight = _highlight;
    target.lineWidth = _lineWidth;
    target.markerWidth = _markerWidth;
    target.mosaicWidth = _mosaicWidth;
    target.tile = _tile;
    target.fontSize = _fontSize;
    target.needsDisplay = YES;
    [target.panel updateBar];
}
- (CGFloat)weight {
    switch (_tool) {
    case ZText:
        return _fontSize;
    case ZMarker:
        return _markerWidth;
    case ZMosaic:
        return _mosaicWidth;
    default:
        return _lineWidth;
    }
}
- (void)changeWeight:(CGFloat)value {
    switch (_tool) {
    case ZText:
        _fontSize = value;
        _field.font = [NSFont systemFontOfSize:value];
        break;
    case ZMarker:
        _markerWidth = value;
        break;
    case ZMosaic:
        _mosaicWidth = value;
        break;
    default:
        _lineWidth = value;
    }
}
- (void)selectTool:(ZTool)tool {
    [self commitText];
    _tool = tool;
    _active = nil;
    self.panel.hiddenBar = NO;
    self.needsDisplay = YES;
    [self.window invalidateCursorRectsForView:self];
    [self.panel updateBar];
}
- (void)resetCursorRects {
    [super resetCursorRects];
    BOOL screen = self.panel.mode == ZScreen;
    [self addCursorRect:self.visibleRect
                 cursor:screen || _tool != ZMove
                            ? (_tool == ZText ? NSCursor.IBeamCursor : NSCursor.crosshairCursor)
                            : NSCursor.openHandCursor];
    if (!screen && self.panel.mode == ZImage) {
        for (int side = 0; side < 2; side++) {
            [self addCursorRect:NSMakeRect(side ? self.bounds.size.width - 6 : 0, 0, 6, self.bounds.size.height)
                         cursor:NSCursor.resizeLeftRightCursor];
            [self addCursorRect:NSMakeRect(0, side ? self.bounds.size.height - 6 : 0, self.bounds.size.width, 6)
                         cursor:NSCursor.resizeUpDownCursor];
        }
    }
}
- (NSPoint)pixel:(NSEvent *)e {
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    return clampPoint(NSMakePoint(p.x / self.scale, p.y / self.scale), (NSRect){NSZeroPoint, _picture.size});
}
- (void)startText:(NSPoint)p existing:(ZMark *)m {
    CGFloat s = self.scale;
    _active = m;
    _start = p;
    if (m) {
        _fontSize = m.width * s;
        _ink = m.color;
        _tool = ZText;
        self.panel.bar.contentView.identifier = nil;
        [self.panel updateBar];
    }
    NSRect r = self.displaySelection;
    CGFloat w = MIN(320, r.size.width);
    CGFloat h = MIN(r.size.height, MAX(40, _fontSize * 1.6));
    CGFloat x = MAX(NSMinX(r), MIN(p.x * s, NSMaxX(r) - MIN(w, 96)));
    CGFloat y = MAX(NSMinY(r), MIN(p.y * s, NSMaxY(r) - h));
    if (!m)
        _start = NSMakePoint(x / s, y / s);
    _field = [[NSTextView alloc] initWithFrame:NSMakeRect(x, y, MIN(w, NSMaxX(r) - x), h)];
    _field.textContainer.lineFragmentPadding = 0;
    _field.font = [NSFont systemFontOfSize:_fontSize weight:NSFontWeightMedium];
    _field.textColor = _ink;
    _field.insertionPointColor = _ink;
    _field.drawsBackground = NO;
    _field.backgroundColor = NSColor.clearColor;
    _field.richText = NO;
    _field.allowsUndo = YES;
    _field.maxSize = NSMakeSize(w, NSMaxY(r) - y);
    _field.string = m.text ?: @"";
    _field.delegate = self;
    [self addSubview:_field];
    [self.window makeFirstResponder:_field];
    self.needsDisplay = YES;
}
- (BOOL)textView:(NSTextView *)textView doCommandBySelector:(SEL)selector {
    if (selector == @selector(insertNewline:) || selector == @selector(cancelOperation:)) {
        if (selector == @selector(cancelOperation:)) {
            [_field removeFromSuperview];
            _field = nil;
            _active = nil;
            self.needsDisplay = YES;
            [self.window makeFirstResponder:self];
        } else
            [self commitText];
        return YES;
    }
    return NO;
}
- (void)commitText {
    if (!_field)
        return;
    NSString *text = [_field.string copy];
    [_field removeFromSuperview];
    _field = nil;
    [self.window makeFirstResponder:self];
    if (text.length) {
        ZMark *m = [ZMark new];
        m.tool = ZText;
        m.a = m.b = _start;
        m.width = _fontSize / self.scale;
        m.color = _ink;
        m.text = text;
        [self checkpoint];
        if (_active)
            _marks[[_marks indexOfObject:_active]] = m;
        else
            [_marks addObject:m];
        _active = m;
    }
    self.needsDisplay = YES;
    [self.panel updateBar];
}
- (void)mouseDown:(NSEvent *)event {
    [self.panel beginSelection];
    [self.window makeKeyAndOrderFront:nil];
    [self commitText];
    [self.window makeFirstResponder:self];
    _gesture = Idle;
    _changed = NO;
    NSPoint p = [self pixel:event];
    _start = p;
    _initial = _selection;
    CGFloat tolerance = 7.0 / self.scale;
    if (self.panel.mode == ZImage && [self.panel beginDrag:event]) {
        _gesture = WindowDrag;
        return;
    }
    if (_active) {
        NSArray<NSValue *> *points = handles(_active);
        for (NSUInteger i = 0; i < points.count; i++) {
            if (dist(p, points[i].pointValue) <= tolerance) {
                _fixed = points[(i + points.count / 2) % points.count].pointValue;
                _before = _active;
                _gesture = Stretch;
                return;
            }
        }
    }
    if (_tool == ZMove || _tool == ZBox || _tool == ZArrow || _tool == ZLine || _tool == ZText) {
        for (ZMark *m in _marks.reverseObjectEnumerator) {
            if (hit(m, p, tolerance + (m.tool == ZText ? 0 : m.width * .5))) {
                _active = m;
                _before = m;
                if (m.tool == ZText && event.clickCount == 2) {
                    [self startText:m.a existing:m];
                    return;
                }
                _gesture = Translate;
                self.needsDisplay = YES;
                return;
            }
        }
    }
    _active = nil;
    if (self.panel.mode == ZScreen && _tool == ZMove && !NSIsEmptyRect(_selection)) {
        NSArray<NSValue *> *pts = corners(_selection);
        for (NSInteger i = 0; i < 4; i++)
            if (dist(p, pts[i].pointValue) <= tolerance) {
                _fixed = pts[(i + 2) % 4].pointValue;
                _gesture = Crop;
                [self.panel.bar orderOut:nil];
                return;
            }
    }
    if (self.panel.mode == ZScreen && !NSPointInRect(p, _selection)) {
        [self invalidateTranslation];
        _fixed = p;
        _selection = NSZeroRect;
        _gesture = Crop;
        _tool = ZMove;
        [_marks removeAllObjects];
        [_past removeAllObjects];
        [_future removeAllObjects];
        [self.panel.bar orderOut:nil];
    } else if (_tool == ZMove) {
        _gesture = self.panel.mode == ZScreen ? CropMove : self.panel.mode == ZLong ? Idle : WindowDrag;
        if (_gesture == CropMove)
            [self.panel.bar orderOut:nil];
    } else if (_tool == ZText) {
        [self startText:p existing:nil];
        return;
    } else {
        [self checkpoint];
        _gesture = Draw;
        _active = [ZMark new];
        _active.a = _active.b = p;
        _active.tool = _tool;
        _active.color = _tool == ZMarker ? [_highlight colorWithAlphaComponent:.41] : _ink;
        _active.width = self.weight / self.scale;
        _active.tile = _tile / self.scale;
        _active.path = [NSBezierPath bezierPath];
        [_active.path moveToPoint:p];
        [_marks addObject:_active];
    }
    self.needsDisplay = YES;
}
- (void)mouseDragged:(NSEvent *)event {
    if (_gesture == Crop || _gesture == CropMove)
        [self invalidateTranslation];
    if (_gesture == WindowDrag) {
        [self.panel drag:event];
        return;
    }
    NSPoint p = [self pixel:event];
    if (_gesture == Crop)
        _selection = NSIntegralRect(span(_fixed, p));
    else if (_gesture == CropMove) {
        NSPoint q = offset(_initial.origin, p.x - _start.x, p.y - _start.y);
        _selection.origin = clampPoint(NSMakePoint(round(q.x), round(q.y)),
                                       NSMakeRect(0, 0, _picture.size.width - _initial.size.width,
                                                  _picture.size.height - _initial.size.height));
    } else if (_gesture != Idle) {
        p = clampPoint(p, _selection);
        if (_gesture == Draw) {
            _active.b = p;
            if (_tool == ZPen || _tool == ZMarker || _tool == ZMosaic)
                [_active.path lineToPoint:p];
        } else {
            if (!_changed) {
                if (dist(p, _start) * self.scale < 1.0)
                    return;
                [self checkpoint];
                _active = [_before copy];
                _marks[[_marks indexOfObject:_before]] = _active;
                _changed = YES;
            }
            if (_gesture == Stretch) {
                if (_before.tool != ZBox && dist(_start, _before.a) < dist(_start, _before.b)) {
                    _active.a = p;
                    _active.b = _fixed;
                } else {
                    _active.a = _fixed;
                    _active.b = p;
                }
            } else {
                NSRect r = span(_before.a, _before.b);
                CGFloat dx =
                    fmin(fmax(p.x - _start.x, NSMinX(_selection) - NSMinX(r)), NSMaxX(_selection) - NSMaxX(r));
                CGFloat dy =
                    fmin(fmax(p.y - _start.y, NSMinY(_selection) - NSMinY(r)), NSMaxY(_selection) - NSMaxY(r));
                _active.a = offset(_before.a, dx, dy);
                _active.b = offset(_before.b, dx, dy);
            }
        }
    }
    self.needsDisplay = YES;
}
- (void)mouseUp:(NSEvent *)event {
    if (_gesture == Crop && (_selection.size.width < 6 || _selection.size.height < 6))
        _selection = NSZeroRect;
    if (_gesture == Draw && (_tool == ZPen || _tool == ZMarker || _tool == ZMosaic))
        _active = nil;
    _before = nil;
    _gesture = Idle;
    self.needsDisplay = YES;
    [self.panel updateBar];
}
- (void)rightMouseDown:(NSEvent *)event {
    [self selectTool:ZMove];
}
- (void)drawMark:(ZMark *)m {
    if (m.tool == ZText) {
        [m.text drawAtPoint:m.a withAttributes:style(m)];
        return;
    }
    NSBezierPath *path = m.path;
    if (m.tool == ZBox)
        path = [NSBezierPath bezierPathWithRect:span(m.a, m.b)];
    if (m.tool == ZLine || m.tool == ZArrow) {
        path = [NSBezierPath bezierPath];
        [path moveToPoint:m.a];
        [path lineToPoint:m.b];
        if (m.tool == ZArrow) {
            CGFloat angle = atan2(m.a.y - m.b.y, m.a.x - m.b.x), size = MIN(m.width * 4, dist(m.a, m.b) / 3);
            for (CGFloat d = -.48; d < .5; d += .96) {
                [path moveToPoint:m.b];
                [path lineToPoint:offset(m.b, cos(angle + d) * size, sin(angle + d) * size)];
            }
        }
    }
    path.lineWidth = m.width;
    path.lineCapStyle = NSLineCapStyleRound;
    path.lineJoinStyle = NSLineJoinStyleRound;
    if (m.tool == ZMosaic) {
        NSNumber *key = @(MAX(2, round(m.tile)));
        NSImage *low = _mosaics[key];
        NSRect full = (NSRect){NSZeroPoint, _picture.size};
        if (!low) {
            NSInteger w = MAX(1, ceil(full.size.width / key.doubleValue)),
                      h = MAX(1, ceil(full.size.height / key.doubleValue));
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
            [NSGraphicsContext saveGraphicsState];
            NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
            NSGraphicsContext.currentContext.imageInterpolation = NSImageInterpolationHigh;
            [_picture drawInRect:NSMakeRect(0, 0, w, h)];
            [NSGraphicsContext restoreGraphicsState];
            low = [[NSImage alloc] initWithCGImage:rep.CGImage size:full.size];
            if (_mosaics.count >= 6)
                [_mosaics removeAllObjects];
            _mosaics[key] = low;
        }
        [NSGraphicsContext saveGraphicsState];
        CGContextRef c = NSGraphicsContext.currentContext.CGContext;
        CGContextSetLineWidth(c, m.width);
        CGContextSetLineCap(c, kCGLineCapRound);
        CGContextSetLineJoin(c, kCGLineJoinRound);
        CGContextAddPath(c, path.CGPath);
        CGContextReplacePathWithStrokedPath(c);
        CGContextAddEllipseInRect(c, NSMakeRect(m.a.x - m.width / 2, m.a.y - m.width / 2, m.width, m.width));
        CGContextClip(c);
        NSGraphicsContext.currentContext.imageInterpolation = NSImageInterpolationNone;
        [low drawInRect:full
                  fromRect:NSZeroRect
                 operation:NSCompositingOperationCopy
                  fraction:1
            respectFlipped:YES
                     hints:nil];
        [NSGraphicsContext restoreGraphicsState];
    } else {
        [m.color set];
        if (path.elementCount <= 1)
            [[NSBezierPath bezierPathWithOvalInRect:NSMakeRect(m.a.x - m.width / 2, m.a.y - m.width / 2,
                                                               m.width, m.width)] fill];
        else
            [path stroke];
    }
}
- (void)drawPixels:(BOOL)preview {
    if (!preview || self.panel.mode == ZLong)
        [_picture drawInRect:(NSRect){NSZeroPoint, _picture.size}
                    fromRect:NSZeroRect
                   operation:NSCompositingOperationCopy
                    fraction:1
              respectFlipped:YES
                       hints:nil];
    [NSGraphicsContext saveGraphicsState];
    NSRectClip(_selection);
    for (ZMark *m in _marks)
        if (m != _active || !_field)
            [self drawMark:m];
    if (_translated)
        [_translation drawAt:_selection.origin];
    [NSGraphicsContext restoreGraphicsState];
    if (!preview)
        return;
    CGFloat unit = 1 / self.scale;
    BOOL screen = self.panel.mode == ZScreen;
    if (screen) {
        NSBezierPath *shade = [NSBezierPath bezierPathWithRect:(NSRect){NSZeroPoint, _picture.size}];
        [shade appendBezierPathWithRect:_selection];
        shade.windingRule = NSWindingRuleEvenOdd;
        [[NSColor colorWithWhite:0 alpha:.44] set];
        [shade fill];
        if (NSIsEmptyRect(_selection)) {
            NSString *hint = @"拖动选取区域     Esc 取消     C 取色";
            [hint drawAtPoint:NSMakePoint(_picture.size.width / 2 - 102 * unit, 28 * unit)
                withAttributes:@{
                    NSFontAttributeName : [NSFont systemFontOfSize:14 * unit],
                    NSForegroundColorAttributeName : NSColor.whiteColor
                }];
            return;
        }
        NSPoint viewPt = [self convertPoint:[self.window mouseLocationOutsideOfEventStream] fromView:nil];
        CGFloat sc = MAX(0.01, self.scale);
        NSPoint cursor = NSMakePoint(viewPt.x / sc, viewPt.y / sc);
        CGImageRef cgImg = [_picture CGImageForProposedRect:NULL context:nil hints:nil];
        NSColor *sample = nil;
        NSString *hex = nil;
        if (cgImg && _picture.size.width > 0 && _picture.size.height > 0) {
            CGFloat sx = CGImageGetWidth(cgImg) / MAX(1, _picture.size.width);
            CGFloat sy = CGImageGetHeight(cgImg) / MAX(1, _picture.size.height);
            NSInteger px = MAX(0, MIN((NSInteger)CGImageGetWidth(cgImg) - 1, (NSInteger)floor(cursor.x * sx)));
            NSInteger py = MAX(0, MIN((NSInteger)CGImageGetHeight(cgImg) - 1, (NSInteger)floor(cursor.y * sy)));
            CGImageRef dot = CGImageCreateWithImageInRect(cgImg, CGRectMake(px, py, 1, 1));
            if (dot) {
                uint8_t rgba[4] = {0};
                CGColorSpaceRef cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
                CGContextRef c = CGBitmapContextCreate(rgba, 1, 1, 8, 4, cs,
                                                       (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
                CGColorSpaceRelease(cs);
                if (c) {
                    CGContextDrawImage(c, CGRectMake(0, 0, 1, 1), dot);
                    CGContextRelease(c);
                    sample = [NSColor colorWithSRGBRed:rgba[0] / 255.0
                                                 green:rgba[1] / 255.0
                                                  blue:rgba[2] / 255.0
                                                 alpha:1.0];
                    hex = [NSString stringWithFormat:@"#%02X%02X%02X", rgba[0], rgba[1], rgba[2]];
                }
                CGImageRelease(dot);
            }
        }
        NSString *sizeText = hex
            ? [NSString stringWithFormat:@"%@  ·  %.0f × %.0f", hex, _selection.size.width, _selection.size.height]
            : [NSString stringWithFormat:@"%.0f × %.0f", _selection.size.width, _selection.size.height];
        NSDictionary *attrs = @{
            NSFontAttributeName : [NSFont monospacedDigitSystemFontOfSize:11.5 * unit
                                                                   weight:NSFontWeightMedium],
            NSForegroundColorAttributeName : NSColor.whiteColor
        };
        NSSize tsize = [sizeText sizeWithAttributes:attrs];
        CGFloat swatchW = sample ? 11 * unit : 0;
        CGFloat gap = sample ? 6 * unit : 0;
        CGFloat padX = 7 * unit, h = 20 * unit;
        CGFloat bw = padX * 2 + swatchW + gap + tsize.width;
        NSRect badge = NSMakeRect(NSMinX(_selection), MAX(0, NSMinY(_selection) - h - 4 * unit), bw, h);
        [[NSColor colorWithWhite:0.08 alpha:.72] setFill];
        [[NSBezierPath bezierPathWithRoundedRect:badge xRadius:5 * unit yRadius:5 * unit] fill];
        if (sample) {
            NSRect sw = NSMakeRect(badge.origin.x + padX, badge.origin.y + (h - swatchW) / 2, swatchW, swatchW);
            [sample setFill];
            NSBezierPath *swp = [NSBezierPath bezierPathWithRoundedRect:sw xRadius:2.5 * unit yRadius:2.5 * unit];
            [swp fill];
            [[NSColor colorWithWhite:1 alpha:.55] setStroke];
            swp.lineWidth = 0.8 * unit;
            [swp stroke];
        }
        [sizeText drawAtPoint:NSMakePoint(badge.origin.x + padX + swatchW + gap,
                                          badge.origin.y + (h - tsize.height) / 2)
               withAttributes:attrs];
    }
    NSColor *edge = screen ? [NSColor colorWithSRGBRed:.53 green:.74 blue:.82 alpha:1]
                           : [NSColor colorWithWhite:.35 alpha:.55];
    [edge set];
    NSFrameRectWithWidth(_selection, unit);
    NSArray *points = _active ? handles(_active) : (screen && _tool == ZMove ? corners(_selection) : @[]);
    for (NSValue *point in points) {
        NSPoint p = point.pointValue;
        NSRect r = NSMakeRect(p.x - 3.5 * unit, p.y - 3.5 * unit, 7 * unit, 7 * unit);
        [NSColor.whiteColor set];
        NSRectFill(r);
        [ZAccent() set];
        NSFrameRectWithWidth(r, unit);
    }
}
- (void)drawRect:(NSRect)dirty {
    [NSGraphicsContext saveGraphicsState];
    NSAffineTransform *transform = [NSAffineTransform transform];
    [transform scaleBy:self.scale];
    [transform concat];
    [self drawPixels:YES];
    [NSGraphicsContext restoreGraphicsState];
}
- (CGImageRef)renderSource {
    BOOL display = _translated;
    _translated = NO;
    CGImageRef image = [self render:YES];
    _translated = display;
    return image;
}
- (CGImageRef)render:(BOOL)withMarks {
    if (NSIsEmptyRect(_selection))
        return NULL;
    if (!withMarks || (!_marks.count && !_translated)) {
        CGImageRef image = [_picture CGImageForProposedRect:NULL context:nil hints:nil];
        return image ? CGImageCreateWithImageInRect(image, _selection) : NULL;
    }
    NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL
                                                                    pixelsWide:_selection.size.width
                                                                    pixelsHigh:_selection.size.height
                                                                 bitsPerSample:8
                                                               samplesPerPixel:4
                                                                      hasAlpha:YES
                                                                      isPlanar:NO
                                                                colorSpaceName:NSDeviceRGBColorSpace
                                                                   bytesPerRow:0
                                                                  bitsPerPixel:0];
    if (!rep)
        return NULL;
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext *graphics = [NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
    CGContextRef c = graphics.CGContext;
    CGContextTranslateCTM(c, -_selection.origin.x, NSMaxY(_selection));
    CGContextScaleCTM(c, 1, -1);
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:c flipped:YES];
    [self drawPixels:NO];
    [NSGraphicsContext restoreGraphicsState];
    return CGImageRetain(rep.CGImage);
}
- (void)mouseMoved:(NSEvent *)event {
    (void)event;
    if (self.panel.mode == ZScreen && !NSIsEmptyRect(_selection))
        self.needsDisplay = YES;
}
@end
