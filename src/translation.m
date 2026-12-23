#import "ui.h"

@interface ZTranslationBlock : NSObject
@property NSRect rect;
@property CGFloat pad;
@property NSAttributedString *line;
@end
@implementation ZTranslationBlock
@end

@implementation ZTranslation {
    NSMutableArray<ZTranslationBlock *> *_blocks;
}
- (NSUInteger)count { return _blocks.count; }

// Fit text once, in the original crop's pixel coordinates. No layout work while dragging.
- (BOOL)add:(NSString *)text rect:(NSRect)r unit:(CGFloat)unit compact:(BOOL)compact {
    for (ZTranslationBlock *other in _blocks)
        if (NSIntersectsRect(r, other.rect))
            return NO;
    if (NSWidth(r) < 15 * unit || NSHeight(r) < 11 * unit)
        return NO;
    CGFloat pad = MIN(4 * unit, NSHeight(r) * .08);
    NSSize available = NSInsetRect(r, pad, pad).size;
    CGFloat lo = 9 * unit, hi = MIN(18 * unit, available.height);
    NSAttributedString *best = nil;
    CGFloat height = 0;
    for (int i = 0; i < 6; i++) {
        CGFloat size = i ? (lo + hi) / 2 : lo;
        NSAttributedString *line = [[NSAttributedString alloc] initWithString:text attributes:@{
            NSFontAttributeName:[NSFont systemFontOfSize:size weight:NSFontWeightMedium],
            NSForegroundColorAttributeName:ZInk()
        }];
        NSRect bounds = [line boundingRectWithSize:NSMakeSize(available.width, CGFLOAT_MAX)
                                           options:NSStringDrawingUsesLineFragmentOrigin | NSStringDrawingUsesFontLeading];
        if (ceil(NSHeight(bounds)) > available.height || NSWidth(bounds) > available.width + 1) {
            if (!best)
                return NO;
            hi = size;
        } else {
            lo = size;
            best = line;
            height = ceil(NSHeight(bounds));
        }
    }
    ZTranslationBlock *block = [ZTranslationBlock new];
    if (compact)
        r.size.height = MIN(NSHeight(r), height + 2 * pad);
    block.rect = r;
    block.pad = pad;
    block.line = best;
    [_blocks addObject:block];
    return YES;
}
static NSRect textBox(id box, NSSize size) {
    if (![box isKindOfClass:NSArray.class] || [box count] != 4)
        return NSZeroRect;
    for (id n in box)
        if (![n isKindOfClass:NSNumber.class] || !isfinite([n doubleValue]) || [n doubleValue] < 0 || [n doubleValue] > 1000)
            return NSZeroRect;
    CGFloat x = [box[0] doubleValue], y = [box[1] doubleValue];
    CGFloat w = [box[2] doubleValue], h = [box[3] doubleValue];
    if (x + w > 1000 || y + h > 1000)
        return NSZeroRect;
    return NSMakeRect(x * size.width / 1000, y * size.height / 1000, w * size.width / 1000, h * size.height / 1000);
}
+ (instancetype)parse:(NSString *)reply size:(NSSize)size scale:(CGFloat)scale {
    ZTranslation *result = [ZTranslation new];
    result->_blocks = [NSMutableArray array];
    CGFloat unit = 1 / MAX(.01, scale);
    NSRange start = [reply rangeOfString:@"{"], end = [reply rangeOfString:@"}" options:NSBackwardsSearch];
    id object = nil;
    if (start.location != NSNotFound && end.location != NSNotFound && start.location < end.location) {
        NSString *json = [reply substringWithRange:NSMakeRange(start.location, end.location - start.location + 1)];
        object = [NSJSONSerialization JSONObjectWithData:[json dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];
    }
    NSArray *blocks = [object isKindOfClass:NSDictionary.class] ? object[@"blocks"] : nil;
    NSMutableArray *lines = [NSMutableArray array];
    if ([blocks isKindOfClass:NSArray.class]) {
        BOOL fits = blocks.count <= 80;
        for (id block in blocks) {
            NSString *line = [block isKindOfClass:NSDictionary.class] ? block[@"text"] : nil;
            if (![line isKindOfClass:NSString.class] || !line.length)
                continue;
            [lines addObject:line];
            if (fits)
                fits = [result add:line rect:textBox(block[@"box"], size) unit:unit compact:NO];
        }
        if (!fits)
            [result->_blocks removeAllObjects];
    }
    result->_text = lines.count ? [lines componentsJoinedByString:@"\n"]
        : ([blocks isKindOfClass:NSArray.class] ? @"没有可翻译的文字" : reply);
    // A plain-text response or overlapping boxes still have a readable inline fallback.
    if (!result.count && result.text.length && result.text.length <= 12000)
        [result add:result.text rect:NSInsetRect((NSRect){NSZeroPoint, size}, 3 * unit, 3 * unit)
               unit:unit compact:YES];
    return result;
}
- (void)drawAt:(NSPoint)origin {
    for (ZTranslationBlock *block in _blocks) {
        NSRect r = NSOffsetRect(block.rect, origin.x, origin.y);
        CGFloat pad = block.pad;
        [ZPlateColor() setFill];
        [[NSBezierPath bezierPathWithRoundedRect:r xRadius:pad yRadius:pad] fill];
        [block.line drawWithRect:NSInsetRect(r, pad, pad)
                         options:NSStringDrawingUsesLineFragmentOrigin | NSStringDrawingUsesFontLeading];
    }
}
@end
