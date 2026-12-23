#import "ui.h"

// Each request owns its draft configuration. Never alter an in-flight generation or follow a redirect.
@interface ZCatalog : NSObject <NSURLSessionTaskDelegate>
@property uint64_t ticket;
@property BOOL messages;
@property NSURL *url;
@property NSString *key;
@property NSMutableOrderedSet<NSString *> *ids;
@property NSURLSession *session;
@end

@implementation ZCatalog
- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
    willPerformHTTPRedirection:(NSHTTPURLResponse *)response newRequest:(NSURLRequest *)request
    completionHandler:(void (^)(NSURLRequest *))completionHandler {
    completionHandler(nil);
}
- (void)finish:(NSString *)error {
    [self.session finishTasksAndInvalidate];
    self.session = nil;
    NSString *result = error ?: [self.ids.array componentsJoinedByString:@"\n"];
    dispatch_async(dispatch_get_main_queue(), ^{
        ZSend(error ? ZModelError : ZModelList, self.ticket, [result dataUsingEncoding:NSUTF8StringEncoding]);
    });
}
- (void)page:(NSUInteger)number after:(NSString *)cursor {
    NSURLComponents *parts = [NSURLComponents componentsWithURL:self.url resolvingAgainstBaseURL:NO];
    if (cursor)
        parts.queryItems = @[[NSURLQueryItem queryItemWithName:self.messages ? @"after_id" : @"after" value:cursor]];
    NSMutableURLRequest *request = [NSMutableURLRequest requestWithURL:parts.URL];
    request.timeoutInterval = 12;
    [request setValue:@"application/json" forHTTPHeaderField:@"Accept"];
    if (self.key.length)
        [request setValue:[@"Bearer " stringByAppendingString:self.key] forHTTPHeaderField:@"Authorization"];
    if (self.messages)
        [request setValue:@"2023-06-01" forHTTPHeaderField:@"anthropic-version"];
    [[self.session dataTaskWithRequest:request completionHandler:^(NSData *bytes, NSURLResponse *response, NSError *err) {
        NSInteger code = [(NSHTTPURLResponse *)response statusCode];
        if (err) {
            [self finish:@"连接失败，请检查网络和接口地址"];
            return;
        }
        if (code == 401 || code == 403) {
            [self finish:@"没有访问权限，请检查 API 密钥"];
            return;
        }
        if ((code == 404 || code == 405) && !number && [self.url.path isEqual:@"/anthropic/v1/models"] &&
            [@[@"api.minimax.cn", @"api.minimax.io"] containsObject:self.url.host.lowercaseString]) {
            self.url = [NSURL URLWithString:@"/v1/models" relativeToURL:self.url].absoluteURL;
            [self page:0 after:nil];
            return;
        }
        if (code < 200 || code >= 300) {
            [self finish:[NSString stringWithFormat:@"列表不可用（%ld），可手动填 ID", (long)code]];
            return;
        }
        id obj = bytes.length && bytes.length <= 8000000
            ? [NSJSONSerialization JSONObjectWithData:bytes options:0 error:nil] : nil;
        NSDictionary *json = [obj isKindOfClass:NSDictionary.class] ? obj : nil;
        id models = json[@"data"] ?: json[@"models"] ?: obj;
        if (![models isKindOfClass:NSArray.class]) {
            [self finish:@"未返回模型列表，可手动填 ID"];
            return;
        }
        for (id item in models) {
            id value = [item isKindOfClass:NSDictionary.class] ? (item[@"id"] ?: item[@"name"] ?: item[@"model"]) : item;
            if (![value isKindOfClass:NSString.class] || [value length] > 300 ||
                [value rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location != NSNotFound)
                continue;
            NSString *name = [value stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
            if (name.length)
                [self.ids addObject:name];
        }
        if ([json[@"has_more"] isKindOfClass:NSNumber.class] && [json[@"has_more"] boolValue]) {
            NSString *last = json[@"last_id"];
            if (number >= 19 || ![last isKindOfClass:NSString.class] || !last.length || [last isEqual:cursor]) {
                [self finish:@"模型列表分页异常，请重试"];
                return;
            }
            [self page:number + 1 after:last];
            return;
        }
        [self finish:self.ids.count ? nil : @"没有可用模型，可手动填 ID"];
    }] resume];
}
@end

void zheye_models(uint64_t ticket, const char *endpoint, const char *key, bool messages) {
    NSURL *base = [NSURL URLWithString:@(endpoint)];
    ZCatalog *catalog = [ZCatalog new];
    catalog.ticket = ticket;
    BOOL local = [@[@"localhost", @"127.0.0.1", @"::1", @"[::1]"] containsObject:base.host.lowercaseString];
    if (!base.host.length || base.user || base.password || base.query || base.fragment ||
        !([base.scheme.lowercaseString isEqual:@"https"] || (local && [base.scheme.lowercaseString isEqual:@"http"]))) {
        [catalog finish:@"请检查接口地址"];
        return;
    }
    if ([base.path hasSuffix:@"/chat/completions"])
        base = base.URLByDeletingLastPathComponent.URLByDeletingLastPathComponent;
    if ([base.path hasSuffix:@"/messages"])
        base = base.URLByDeletingLastPathComponent;
    BOOL version = messages && ![base.lastPathComponent isEqual:@"v1"];
    catalog.url = [base URLByAppendingPathComponent:version ? @"v1/models" : @"models"];
    catalog.key = @(key);
    catalog.messages = messages;
    catalog.ids = [NSMutableOrderedSet orderedSet];
    NSURLSessionConfiguration *config = NSURLSessionConfiguration.ephemeralSessionConfiguration;
    config.requestCachePolicy = NSURLRequestReloadIgnoringLocalCacheData;
    config.HTTPShouldSetCookies = NO;
    catalog.session = [NSURLSession sessionWithConfiguration:config delegate:catalog delegateQueue:nil];
    [catalog page:0 after:nil];
}
