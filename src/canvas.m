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
    NSPoint _ocrDragStart, _ocrDragCurrent;
    NSInteger _ocrDragMode;
    NSInteger _ocrAnchorCaret;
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
        _ocrAnchorCaret = -1;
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
    NSCursor *baseCursor = _ocrActive
        ? NSCursor.IBeamCursor
        : (screen || _tool != ZMove
               ? (_tool == ZText ? NSCursor.IBeamCursor : NSCursor.crosshairCursor)
               : NSCursor.openHandCursor);
    [self addCursorRect:self.visibleRect cursor:baseCursor];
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
- (void)clearOCRSelection {
    for (ZOCRBlock *b in _ocrBlocks)
        b.selectedChars = [NSIndexSet indexSet];
    self.needsDisplay = YES;
}
- (void)selectAllOCR {
    for (ZOCRBlock *b in _ocrBlocks)
        b.selectedChars = [NSIndexSet indexSetWithIndexesInRange:NSMakeRange(0, b.charRects.count)];
    self.needsDisplay = YES;
}
- (NSUInteger)selectedOCRCharCount {
    __block NSUInteger nonSpace = 0;
    NSUInteger total = 0;
    for (ZOCRBlock *b in _ocrBlocks) {
        if (!b.selectedChars.count)
            continue;
        total += b.selectedChars.count;
        [b.selectedChars enumerateIndexesUsingBlock:^(NSUInteger idx, BOOL *stop) {
            (void)stop;
            if (idx < b.charRanges.count) {
                NSString *ch = [b.text substringWithRange:b.charRanges[idx].rangeValue];
                if ([ch stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length)
                    nonSpace++;
            }
        }];
    }
    return nonSpace > 0 ? nonSpace : total;
}
- (NSString *)selectedOCRText {
    NSMutableArray<NSString *> *lines = [NSMutableArray array];
    for (ZOCRBlock *b in _ocrBlocks) {
        if (!b.selectedChars.count)
            continue;
        NSMutableString *line = [NSMutableString string];
        [b.selectedChars enumerateIndexesUsingBlock:^(NSUInteger idx, BOOL *stop) {
            (void)stop;
            if (idx < b.charRanges.count)
                [line appendString:[b.text substringWithRange:b.charRanges[idx].rangeValue]];
        }];
        if (line.length)
            [lines addObject:line];
    }
    return [lines componentsJoinedByString:@"\n"];
}
- (NSPoint)ocrLocalPoint:(NSEvent *)event {
    NSPoint raw = [self convertPoint:event.locationInWindow fromView:nil];
    CGFloat sc = MAX(0.01, self.scale);
    return NSMakePoint(raw.x / sc - _selection.origin.x, raw.y / sc - _selection.origin.y);
}
- (NSInteger)ocrBlockAtPoint:(NSPoint)pt pad:(CGFloat)pad {
    for (NSInteger i = 0; i < (NSInteger)_ocrBlocks.count; i++) {
        if (NSPointInRect(pt, NSInsetRect(_ocrBlocks[i].rect, -pad, -pad)))
            return i;
    }
    return NSNotFound;
}
- (NSInteger)ocrCaretInBlock:(ZOCRBlock *)b atX:(CGFloat)x {
    for (NSUInteger ci = 0; ci < b.charRects.count; ci++) {
        if (x < NSMidX(b.charRects[ci].rectValue))
            return (NSInteger)ci;
    }
    return (NSInteger)b.charRects.count;
}
- (NSInteger)ocrGlobalCaretAtPoint:(NSPoint)pt allowNearest:(BOOL)allowNearest pad:(CGFloat)pad {
    if (!_ocrBlocks.count)
        return NSNotFound;
    NSInteger bi = [self ocrBlockAtPoint:pt pad:pad];
    if (bi == NSNotFound) {
        if (!allowNearest)
            return NSNotFound;
        CGFloat bestDist = CGFLOAT_MAX;
        for (NSInteger i = 0; i < (NSInteger)_ocrBlocks.count; i++) {
            NSRect r = _ocrBlocks[i].rect;
            CGFloat dx = pt.x < NSMinX(r) ? (NSMinX(r) - pt.x) : (pt.x > NSMaxX(r) ? (pt.x - NSMaxX(r)) : 0);
            CGFloat dy = pt.y < NSMinY(r) ? (NSMinY(r) - pt.y) : (pt.y > NSMaxY(r) ? (pt.y - NSMaxY(r)) : 0);
            CGFloat d = dx * dx + (dy * 3.0) * (dy * 3.0);
            if (d < bestDist) {
                bestDist = d;
                bi = i;
            }
        }
    }
    if (bi == NSNotFound)
        return NSNotFound;
    NSInteger prefix = 0;
    for (NSInteger i = 0; i < bi; i++)
        prefix += (NSInteger)_ocrBlocks[i].charRects.count;
    ZOCRBlock *b = _ocrBlocks[bi];
    if (allowNearest) {
        if (pt.y < NSMinY(b.rect) - b.rect.size.height * 0.65)
            return prefix;
        if (pt.y > NSMaxY(b.rect) + b.rect.size.height * 0.65)
            return prefix + (NSInteger)b.charRects.count;
    }
    return prefix + [self ocrCaretInBlock:b atX:pt.x];
}
- (void)selectOCRCaretFrom:(NSInteger)caretA to:(NSInteger)caretB {
    NSInteger lo = MIN(caretA, caretB), hi = MAX(caretA, caretB);
    NSInteger base = 0;
    for (ZOCRBlock *b in _ocrBlocks) {
        NSInteger n = (NSInteger)b.charRects.count;
        NSInteger s = MAX(lo, base) - base;
        NSInteger e = MIN(hi, base + n) - base;
        if (e > s)
            b.selectedChars = [NSIndexSet indexSetWithIndexesInRange:NSMakeRange((NSUInteger)s, (NSUInteger)(e - s))];
        else
            b.selectedChars = [NSIndexSet indexSet];
        base += n;
    }
    self.needsDisplay = YES;
}
static int ocrCharKind(NSString *ch) {
    if (!ch.length)
        return 0;
    unichar u = [ch characterAtIndex:0];
    if ([[NSCharacterSet whitespaceAndNewlineCharacterSet] characterIsMember:u])
        return 1;
    if ((u >= 'a' && u <= 'z') || (u >= 'A' && u <= 'Z') || (u >= '0' && u <= '9') ||
        u == '_' || u == '-' || u == '.')
        return 2;
    if (u >= 0x2E80 && ![[NSCharacterSet punctuationCharacterSet] characterIsMember:u] &&
        u != 0x3001 && u != 0x3002 && u != 0xFF0C && u != 0xFF1A && u != 0xFF1B &&
        u != 0xFF01 && u != 0xFF1F && u != 0xFF08 && u != 0xFF09 && u != 0x3010 && u != 0x3011)
        return 3;
    return 4;
}
- (NSRange)ocrWordRangeInBlock:(ZOCRBlock *)b atX:(CGFloat)x {
    NSUInteger n = b.charRects.count;
    if (!n)
        return NSMakeRange(0, 0);
    NSUInteger hit = n - 1;
    CGFloat best = CGFLOAT_MAX;
    for (NSUInteger i = 0; i < n; i++) {
        NSRect cr = b.charRects[i].rectValue;
        if (x >= NSMinX(cr) && x <= NSMaxX(cr)) {
            hit = i;
            break;
        }
        CGFloat d = fabs(x - NSMidX(cr));
        if (d < best) {
            best = d;
            hit = i;
        }
    }
    int kind = ocrCharKind([b.text substringWithRange:b.charRanges[hit].rangeValue]);
    if (kind == 4)
        return NSMakeRange(hit, 1);
    NSUInteger lo = hit, hi = hit;
    while (lo > 0 && ocrCharKind([b.text substringWithRange:b.charRanges[lo - 1].rangeValue]) == kind)
        lo--;
    while (hi + 1 < n && ocrCharKind([b.text substringWithRange:b.charRanges[hi + 1].rangeValue]) == kind)
        hi++;
    return NSMakeRange(lo, hi - lo + 1);
}
- (void)mouseDown:(NSEvent *)event {
    if (_ocrActive && _ocrBlocks.count) {
        [self.window makeKeyAndOrderFront:nil];
        [self.window makeFirstResponder:self];
        CGFloat sc = MAX(0.01, self.scale);
        CGFloat pad = 5.0 / sc;
        NSPoint pt = [self ocrLocalPoint:event];
        NSInteger hitBlock = [self ocrBlockAtPoint:pt pad:pad];
        if (event.clickCount >= 3 && hitBlock != NSNotFound) {
            [self clearOCRSelection];
            ZOCRBlock *b = _ocrBlocks[hitBlock];
            b.selectedChars = [NSIndexSet indexSetWithIndexesInRange:NSMakeRange(0, b.charRects.count)];
            _ocrDragMode = 0;
            self.needsDisplay = YES;
            [self.panel updateBar];
            return;
        }
        if (event.clickCount == 2 && hitBlock != NSNotFound) {
            [self clearOCRSelection];
            ZOCRBlock *b = _ocrBlocks[hitBlock];
            NSRange wr = [self ocrWordRangeInBlock:b atX:pt.x];
            b.selectedChars = [NSIndexSet indexSetWithIndexesInRange:wr];
            NSInteger prefix = 0;
            for (NSInteger i = 0; i < hitBlock; i++)
                prefix += (NSInteger)_ocrBlocks[i].charRects.count;
            _ocrAnchorCaret = prefix + (NSInteger)wr.location;
            _ocrDragMode = 0;
            self.needsDisplay = YES;
            [self.panel updateBar];
            return;
        }
        NSInteger caret = [self ocrGlobalCaretAtPoint:pt allowNearest:NO pad:pad];
        if ((event.modifierFlags & NSEventModifierFlagShift) && _ocrAnchorCaret >= 0) {
            NSInteger target = caret != NSNotFound ? caret : [self ocrGlobalCaretAtPoint:pt allowNearest:YES pad:pad];
            if (target != NSNotFound) {
                [self selectOCRCaretFrom:_ocrAnchorCaret to:target];
                _ocrDragMode = 1;
                [self.panel updateBar];
                return;
            }
        }
        if (caret != NSNotFound) {
            [self clearOCRSelection];
            _ocrAnchorCaret = caret;
            _ocrDragStart = _ocrDragCurrent = pt;
            _ocrDragMode = 1;
            [self.panel updateBar];
        } else {
            [self clearOCRSelection];
            _ocrAnchorCaret = -1;
            _ocrDragStart = _ocrDragCurrent = pt;
            _ocrDragMode = 2;
            [self.panel updateBar];
        }
        return;
    }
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
    if (_ocrActive && _ocrBlocks.count) {
        CGFloat sc = MAX(0.01, self.scale);
        NSPoint pt = [self ocrLocalPoint:event];
        _ocrDragCurrent = pt;
        if (_ocrDragMode == 1 && _ocrAnchorCaret >= 0) {
            NSInteger focus = [self ocrGlobalCaretAtPoint:pt allowNearest:YES pad:5.0 / sc];
            if (focus != NSNotFound) {
                [self selectOCRCaretFrom:_ocrAnchorCaret to:focus];
                [self.panel updateBar];
            }
        } else if (_ocrDragMode == 2) {
            NSRect dragRect = NSMakeRect(MIN(_ocrDragStart.x, _ocrDragCurrent.x),
                                         MIN(_ocrDragStart.y, _ocrDragCurrent.y),
                                         fabs(_ocrDragCurrent.x - _ocrDragStart.x),
                                         fabs(_ocrDragCurrent.y - _ocrDragStart.y));
            if (dragRect.size.width > 2 / sc || dragRect.size.height > 2 / sc) {
                for (ZOCRBlock *b in _ocrBlocks) {
                    NSMutableIndexSet *picked = [NSMutableIndexSet indexSet];
                    for (NSUInteger ci = 0; ci < b.charRects.count; ci++) {
                        if (NSIntersectsRect(dragRect, b.charRects[ci].rectValue))
                            [picked addIndex:ci];
                    }
                    b.selectedChars = picked;
                }
            } else {
                [self clearOCRSelection];
            }
            self.needsDisplay = YES;
            [self.panel updateBar];
        }
        return;
    }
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
    if (_ocrActive && _ocrBlocks.count) {
        _ocrDragMode = 0;
        self.needsDisplay = YES;
        [self.panel updateBar];
        return;
    }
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
    if (_ocrActive && _ocrBlocks.count) {
        NSMenu *menu = [[NSMenu alloc] initWithTitle:@"OCR"];
        SEL copySel = NSSelectorFromString([self selectedOCRCharCount] ? @"ocrCopySelected:" : @"ocrCopyAll:");
        NSString *copyTitle = [self selectedOCRCharCount] ? @"复制选中文字" : @"复制全部文字";
        NSMenuItem *copyItem = [[NSMenuItem alloc] initWithTitle:copyTitle action:copySel keyEquivalent:@"c"];
        copyItem.target = self.panel;
        [menu addItem:copyItem];
        NSMenuItem *allItem = [[NSMenuItem alloc] initWithTitle:@"全选文字"
                                                         action:NSSelectorFromString(@"ocrSelectAll:")
                                                  keyEquivalent:@"a"];
        allItem.target = self.panel;
        [menu addItem:allItem];
        NSMenuItem *noteItem = [[NSMenuItem alloc] initWithTitle:@"打开为便签"
                                                          action:NSSelectorFromString(@"ocrToNote:")
                                                   keyEquivalent:@""];
        noteItem.target = self.panel;
        [menu addItem:noteItem];
        [menu addItem:NSMenuItem.separatorItem];
        NSMenuItem *exitItem = [[NSMenuItem alloc] initWithTitle:@"退出文字提取"
                                                          action:NSSelectorFromString(@"ocrExit:")
                                                   keyEquivalent:@""];
        exitItem.target = self.panel;
        [menu addItem:exitItem];
        [NSMenu popUpContextMenu:menu withEvent:event forView:self];
        return;
    }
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
    if (preview && _ocrActive && _ocrBlocks.count) {
        CGFloat u = 1 / MAX(0.01, self.scale);
        NSBezierPath *dim = [NSBezierPath bezierPathWithRect:_selection];
        for (ZOCRBlock *b in _ocrBlocks) {
            NSRect br = NSOffsetRect(b.rect, _selection.origin.x, _selection.origin.y);
            br = NSInsetRect(br, -3 * u, -2 * u);
            [dim appendBezierPath:[NSBezierPath bezierPathWithRoundedRect:br xRadius:4 * u yRadius:4 * u]];
        }
        dim.windingRule = NSWindingRuleEvenOdd;
        [[NSColor colorWithWhite:0 alpha:0.36] setFill];
        [dim fill];
        for (ZOCRBlock *b in _ocrBlocks) {
            NSRect br = NSOffsetRect(b.rect, _selection.origin.x, _selection.origin.y);
            br = NSInsetRect(br, -3 * u, -2 * u);
            NSBezierPath *bp = [NSBezierPath bezierPathWithRoundedRect:br xRadius:4 * u yRadius:4 * u];
            [[NSColor colorWithWhite:1 alpha:0.55] setStroke];
            bp.lineWidth = 0.85 * u;
            [bp stroke];
        }
        // Translucent Live Text style sky-blue character highlight (underlying crisp glyphs stay 100% readable).
        NSColor *selFill = [NSColor colorWithSRGBRed:0.06 green:0.48 blue:1.0 alpha:0.22];
        [selFill setFill];
        for (ZOCRBlock *b in _ocrBlocks) {
            if (!b.selectedChars.count)
                continue;
            [b.selectedChars enumerateRangesUsingBlock:^(NSRange range, BOOL *stop) {
                (void)stop;
                NSRect merged = NSZeroRect;
                for (NSUInteger ci = range.location; ci < NSMaxRange(range) && ci < b.charRects.count; ci++) {
                    NSRect cr = b.charRects[ci].rectValue;
                    merged = NSIsEmptyRect(merged) ? cr : NSUnionRect(merged, cr);
                }
                if (!NSIsEmptyRect(merged)) {
                    NSRect hr = NSOffsetRect(merged, _selection.origin.x, _selection.origin.y);
                    hr = NSInsetRect(hr, -0.5 * u, -1.0 * u);
                    [[NSBezierPath bezierPathWithRoundedRect:hr xRadius:1.6 * u yRadius:1.6 * u] fill];
                }
            }];
        }
        if (_ocrDragMode == 2) {
            CGFloat dw = fabs(_ocrDragCurrent.x - _ocrDragStart.x);
            CGFloat dh = fabs(_ocrDragCurrent.y - _ocrDragStart.y);
            if (dw > 2 * u || dh > 2 * u) {
                NSRect dragRect = NSOffsetRect(
                    NSMakeRect(MIN(_ocrDragStart.x, _ocrDragCurrent.x),
                               MIN(_ocrDragStart.y, _ocrDragCurrent.y), dw, dh),
                    _selection.origin.x, _selection.origin.y);
                [[ZAccent() colorWithAlphaComponent:0.12] setFill];
                NSRectFillUsingOperation(dragRect, NSCompositingOperationSourceOver);
                [[ZAccent() colorWithAlphaComponent:0.65] setStroke];
                NSFrameRectWithWidth(dragRect, 1.0 * u);
            }
        }
    }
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
    if (_ocrActive && _ocrBlocks.count) {
        CGFloat sc = MAX(0.01, self.scale);
        NSPoint pt = [self ocrLocalPoint:event];
        if ([self ocrBlockAtPoint:pt pad:5.0 / sc] != NSNotFound)
            [NSCursor.IBeamCursor set];
        else
            [NSCursor.crosshairCursor set];
    }
    if (self.panel.mode == ZScreen && !NSIsEmptyRect(_selection))
        self.needsDisplay = YES;
}
@end
