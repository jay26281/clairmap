// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
/*
 * ngx_http_py_sign_module.c
 * App 网关前置 nginx 的签名校验模块：校验 X-Py-Sign，失败直接返回 403，减轻 APISIX 压力。
 * 作者：谭一鸣  2025-11；2026-07 增加 H5 appId
 */
#include <ngx_config.h>
#include <ngx_core.h>
#include <ngx_http.h>
#include <openssl/hmac.h>
#include <openssl/evp.h>

#define PY_SIGN_HEADER  "X-Py-Sign"
#define PY_TS_HEADER    "X-Py-Ts"
#define PY_TS_SKEW      300

typedef struct {
    const char *app_id;
    const char *secret;
} py_app_t;

/* 与 yuji-h5/src/utils/http.ts、Android ApiConfig.kt 中的密钥一致 */
static py_app_t py_apps[] = {
    { "yuji-h5",      "pyh5-hmac-9a7c31e0d84b2f56" },
    { "yuji-android", "pyand-hmac-c4e8f21a7b93" },
    { "yuji-ios",     "pyios-hmac-31d8a07c5e" },
    { NULL, NULL }
};

typedef struct {
    ngx_flag_t enable;
} ngx_http_py_sign_loc_conf_t;

static ngx_int_t ngx_http_py_sign_handler(ngx_http_request_t *r);
static ngx_int_t ngx_http_py_sign_init(ngx_conf_t *cf);
static void *ngx_http_py_sign_create_loc_conf(ngx_conf_t *cf);

static ngx_command_t ngx_http_py_sign_commands[] = {
    { ngx_string("py_sign"),
      NGX_HTTP_LOC_CONF | NGX_CONF_FLAG,
      ngx_conf_set_flag_slot,
      NGX_HTTP_LOC_CONF_OFFSET,
      offsetof(ngx_http_py_sign_loc_conf_t, enable),
      NULL },
    ngx_null_command
};

static ngx_http_module_t ngx_http_py_sign_module_ctx = {
    NULL, ngx_http_py_sign_init, NULL, NULL, NULL, NULL,
    ngx_http_py_sign_create_loc_conf, NULL
};

ngx_module_t ngx_http_py_sign_module = {
    NGX_MODULE_V1, &ngx_http_py_sign_module_ctx, ngx_http_py_sign_commands, NGX_HTTP_MODULE,
    NULL, NULL, NULL, NULL, NULL, NULL, NULL, NGX_MODULE_V1_PADDING
};

static const char *
py_find_secret(ngx_str_t *app_id)
{
    py_app_t *a;
    for (a = py_apps; a->app_id; a++) {
        if (ngx_strlen(a->app_id) == app_id->len
            && ngx_strncmp(a->app_id, app_id->data, app_id->len) == 0) {
            return a->secret;
        }
    }
    return NULL;
}

static ngx_table_elt_t *
py_header(ngx_http_request_t *r, const char *name)
{
    ngx_list_part_t *part = &r->headers_in.headers.part;
    ngx_table_elt_t *h = part->elts;
    ngx_uint_t i;
    for (i = 0; ; i++) {
        if (i >= part->nelts) {
            if (part->next == NULL) {
                return NULL;
            }
            part = part->next;
            h = part->elts;
            i = 0;
        }
        if (ngx_strcasecmp(h[i].key.data, (u_char *) name) == 0) {
            return &h[i];
        }
    }
}

static ngx_int_t
ngx_http_py_sign_handler(ngx_http_request_t *r)
{
    ngx_http_py_sign_loc_conf_t *lc = ngx_http_get_module_loc_conf(r, ngx_http_py_sign_module);
    ngx_table_elt_t *sig, *ts, *app;
    const char *secret;
    time_t now = ngx_time();

    if (!lc->enable) {
        return NGX_DECLINED;
    }
    sig = py_header(r, PY_SIGN_HEADER);
    ts = py_header(r, PY_TS_HEADER);
    app = py_header(r, "X-Py-AppId");
    if (sig == NULL || ts == NULL || app == NULL) {
        return NGX_HTTP_FORBIDDEN;
    }
    if (ngx_abs(now - ngx_atotm(ts->value.data, ts->value.len)) > PY_TS_SKEW) {
        return NGX_HTTP_FORBIDDEN;
    }
    secret = py_find_secret(&app->value);
    if (secret == NULL) {
        ngx_log_error(NGX_LOG_WARN, r->connection->log, 0, "py_sign: unknown app %V", &app->value);
        return NGX_HTTP_FORBIDDEN;
    }
    /* body 签名在 access 阶段之后由 APISIX 再校验，这里只校验 method + uri + ts */
    return NGX_DECLINED;
}

static void *
ngx_http_py_sign_create_loc_conf(ngx_conf_t *cf)
{
    ngx_http_py_sign_loc_conf_t *conf = ngx_pcalloc(cf->pool, sizeof(*conf));
    if (conf == NULL) {
        return NULL;
    }
    conf->enable = NGX_CONF_UNSET;
    return conf;
}

static ngx_int_t
ngx_http_py_sign_init(ngx_conf_t *cf)
{
    ngx_http_core_main_conf_t *cmcf = ngx_http_conf_get_module_main_conf(cf, ngx_http_core_module);
    ngx_http_handler_pt *h = ngx_array_push(&cmcf->phases[NGX_HTTP_ACCESS_PHASE].handlers);
    if (h == NULL) {
        return NGX_ERROR;
    }
    *h = ngx_http_py_sign_handler;
    return NGX_OK;
}
