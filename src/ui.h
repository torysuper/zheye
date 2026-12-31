#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>

typedef NS_ENUM(NSInteger, ZTool) {
    ZMove,
    ZBox,
    ZArrow,
    ZLine,
    ZPen,
    ZMarker,
    ZMosaic,
    ZText,
    ZUndo,
    ZRedo,
    ZScroll,
    ZOCR,
    ZAI,
    ZClose,
    ZPin,
    ZSave,
    ZCopy,
    ZSaveNote
};
typedef NS_ENUM(NSInteger, ZMode) { ZScreen, ZImage, ZLong, ZNote, ZFile };
typedef NS_ENUM(uint32_t, ZMessage) {
    ZExportPath,
    ZDirectory,
    ZOriginal,
    ZClosed,
    ZCopyNote,
    ZNewNote,
    ZShotCopy,
    ZShotSave,
    ZShotHistory,
    ZPinCopy,
    ZPinSave,
    ZFailure,
    ZSettings,
    ZModelList,
    ZModelError,
    ZConfigExport,
    ZConfigImport
};
typedef void (*ZCallback)(uint32_t, uint64_t, const void *, size_t);
void ZSend(ZMessage event, uint64_t key, NSData *data);
void ZFail(NSString *error);
void ZOutput(CGImageRef image, ZMessage kind);
@class ZPanel;
ZPanel *ZOpenImage(CGImageRef image, ZMode mode, NSScreen *screen);
void ZPinLong(CGImageRef image, NSScreen *screen, NSRect anchor);
void ZOpenNote(NSString *text, ZPanel *capture);
void ZBeginScroll(NSScreen *screen, NSRect region);
void ZStopScroll(void);
void ZFilter(CGDirectDisplayID displayID, void (^done)(SCContentFilter *filter));
// Same layout and ordering as NativeAiConfig and AiAction in Rust.
typedef NS_ENUM(int32_t, ZAIAction) {
    ZTranslate = 1, ZExtract, ZSummarize, ZVisionOCR, ZVisionExtract, ZVisionTranslate, ZVisionSummarize
};
typedef struct {
    const char *thinking;
    uint32_t maxTokens, timeoutSecs;
    int32_t temperature, topP; // Hundredths, -1 to omit.
} ZGeneration;
typedef struct {
    const char *endpoint, *model, *visionModel;
    const char *prompts[5]; // ZTranslate through ZVisionExtract
    bool messages;
    ZGeneration generation[2];
} ZAIConfig;
void zheye_ai_config(const ZAIConfig *config, const char *key);
void zheye_models(uint64_t ticket, const char *endpoint, const char *key, bool messages);
int32_t zheye_import_legacy_key(const char *account, uint8_t *buffer, size_t capacity);
// Only counts and task metadata cross this boundary. -1 denotes an absent count.
typedef struct {
    const char *model;
    int64_t input, output, total, cacheRead, cacheWrite, reasoning, durationMs;
    int32_t task;
    bool limited;
} ZUsage;
typedef void (*ZUsageCallback)(const ZUsage *);
void zheye_set_usage_callback(ZUsageCallback callback);
void zheye_ai_action(const uint8_t *bytes, size_t len, bool isImage, int op);
void ZActions(ZPanel *source, NSString *text, CGImageRef image, NSInteger operation);
void zheye_set_appearance(uint32_t mode);
void zheye_set_color_theme(uint32_t scheme);
bool zheye_system_is_dark(void);
void zheye_toggle_pins_visible(void);
@interface ZOCRBlock : NSObject
@property NSRect rect; // Line rect in _selection pixel coordinates (top-left origin)
@property NSString *text;
@property NSArray<NSValue *> *charRects; // One NSRect per UTF-16 code unit / composed char range
@property NSArray<NSValue *> *charRanges; // Corresponding NSRange in `text` for each entry in `charRects`
@property NSIndexSet *selectedChars; // Selected indices into `charRects`
@end

NSArray<ZOCRBlock *> *ZRecognizeBlocks(CGImageRef image);
void zheye_set_ocr_before_ai(bool enabled);
void zheye_warmup_ocr(void);
NSString *ZRecognizeText(CGImageRef image);
void zheye_remember_previous_app(void);
void zheye_paste_to_previous(void);
bool zheye_post_event_access(void);
void zheye_request_post_event_access(void);
uint32_t zheye_launch_at_login_status(void);
bool zheye_set_launch_at_login(bool enabled);
void zheye_set_dock_icon(bool show);
void zheye_activate_app(void);
void zheye_install_app_menu(void);
void zheye_filename_parts(int64_t seconds, char *output, size_t count);
bool zheye_resolve_file_url(const char *input, char *output, size_t capacity);
NSAppearance *ZAppearance(void);
NSColor *ZAccent(void);
NSColor *ZInk(void);
NSColor *ZPlateColor(void);
NSColor *ZSelected(void);
NSColor *ZBorder(void);
NSPanel *ZPlate(NSSize size);
NSButton *ZButton(NSView *view, CGFloat x, NSString *symbol, NSString *tip, id target, SEL action);

@class ZCanvas;
@interface ZPanel : NSPanel <NSWindowDelegate>
@property uint64_t pinID;
@property ZMode mode;
@property NSPanel *bar;
@property BOOL hiddenBar;
@property BOOL aiMenuOpen;
@property ZCanvas *canvas;
@property(weak) ZPanel *captureOwner;
@property CAShapeLayer *initialShade;
@property NSArray<NSValue *> *windowRects;
@property NSRect suggested;
@property NSEvent *selectionDown;
- (void)beginSelection;
@property NSTextView *note;
@property NSString *original;
@property NSURL *file;
@property NSRect dragFrame;
@property NSPoint dragAt;
@property NSUInteger edges;
- (void)placeBar;
- (void)updateBar;
- (void)performTool:(ZTool)tool;
- (BOOL)beginDrag:(NSEvent *)event;
- (void)drag:(NSEvent *)event;
@end

@interface ZPanel (Recommendation)
- (void)recommendWindows:(NSArray<NSDictionary *> *)windows frontPID:(pid_t)pid;
- (void)showSuggestion:(NSRect)rect;
- (BOOL)handleRecommendation:(NSEvent *)event;
@end

@interface ZTranslation : NSObject
@property(readonly) NSString *text;
@property(readonly) NSUInteger count;
+ (instancetype)parse:(NSString *)reply size:(NSSize)size scale:(CGFloat)scale;
- (void)drawAt:(NSPoint)origin;
@end

@interface ZCanvas : NSView <NSTextViewDelegate>
@property NSImage *picture;
@property NSRect selection;
@property ZTool tool;
@property NSColor *ink;
@property NSColor *highlight;
@property CGFloat lineWidth, markerWidth, mosaicWidth, tile, fontSize;
@property BOOL movingWindow;
@property NSTextView *field;
@property ZTranslation *translation;
@property BOOL translated;
@property NSArray<ZOCRBlock *> *ocrBlocks;
@property BOOL ocrActive;
@property BOOL ocrBusy;
@property NSUInteger revision;
- (CGFloat)scale;
- (CGImageRef)renderSource CF_RETURNS_RETAINED;
@property(readonly) BOOL canUndo, canRedo, hasMarks;
- (CGFloat)weight;
- (void)changeWeight:(CGFloat)width;
- (void)commitText;
- (void)undo:(BOOL)redo;
- (void)removeSelected;
- (NSString *)selectedOCRText;
- (NSUInteger)selectedOCRCharCount;
- (void)selectAllOCR;
- (void)clearOCRSelection;
- (void)copyMarksTo:(ZCanvas *)target;
- (CGImageRef)render:(BOOL)withMarks CF_RETURNS_RETAINED;
- (void)selectTool:(ZTool)tool;
- (NSRect)displaySelection;
@end
