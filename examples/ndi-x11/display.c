/* Minimal NDI reference renderer: a single root button, using Xlib.
 * No dependency on NXVM internals. Unsupported components/patches fail closed. */
#include "nexa/ndi.h"
#include <X11/Xlib.h>
#include <string.h>

static const char manifest[] =
    "component 30005 button\n"
    "property 30005 30006 text string\n"
    "property 30005 30007 disabled bool\n"
    "event 30005 30008 click -\n";
typedef struct {
    uint8_t generation[8], node[8];
    /* As much of the label as the button shows. */
    char text[64];
    size_t text_len;
    int present, listening, disabled;
} Model;
static Model model;
static Display *display;
static Window window;
static GC gc;
static Atom wm_delete, wm_protocols;
static int rooted, closing;
static uint8_t message[33];

static uint64_t u64(const uint8_t *p) { uint64_t n = 0; for (int i = 7; i >= 0; --i) n = n << 8 | p[i]; return n; }
static int id(const uint8_t *p, unsigned n) {
    for (size_t i = 0; i < 16; ++i) { if (p[i] != (uint8_t)n) return 0; n >>= 8; }
    return n == 0;
}
static int zero(const uint8_t *p, size_t n) {
    while (n--) if (*p++) return 0;
    return 1;
}
static int node_is(const Model *m, const uint8_t *p) { return m->present && !memcmp(m->node, p, 8); }
static int parse(Model *m, const uint8_t *p, size_t len) {
    if (len < 16) return 0;
    memcpy(m->generation, p, 8);
    uint64_t count = u64(p + 8); p += 16; len -= 16;
    for (uint64_t i = 0; i < count; ++i) {
        if (!len) return 0;
        unsigned tag = *p++; --len;
        size_t used = 0;
        switch (tag) {
        case 0: m->present = 0; m->text_len = 0; break;
        case 1:
            if (len < 49 || m->present || !id(p+8,30005) || u64(p+24)!=UINT64_MAX || !zero(p+32,17)) return 0;
            memcpy(m->node,p,8); m->present=1; m->listening=0; m->disabled=0; m->text_len=0; used=49; break;
        case 2:
            if (len < 25 || !node_is(m,p)) return 0;
            if (id(p+8,30006) && p[24]==3) {
                uint64_t n;
                p+=25; len-=25;
                if (!nexa_ndi_uint(&p,&len,&n) || n>len) return 0;
                used=(size_t)n;
                m->text_len=used<sizeof(m->text)?used:sizeof(m->text);
                memcpy(m->text,p,m->text_len);
            } else if (id(p+8,30007) && p[24]==2 && len>=26 && p[25]<=1) {
                m->disabled=p[25]; used=26;
            } else return 0;
            break;
        case 3: case 6:
            if (len<24 || !node_is(m,p) || !id(p+8,30008)) return 0;
            m->listening=tag==3; used=24; break;
        case 4:
            if (len<8 || !node_is(m,p)) return 0;
            m->present=0; m->text_len=0; used=8; break;
        case 5:
            if (len<16 || !node_is(m,p) || u64(p+8)!=0) return 0;
            used=16; break;
        default: return 0;
        }
        p+=used; len-=used;
    }
    return len==0;
}
static int init(void) {
    if (display) return 1;
    display=XOpenDisplay(NULL); if (!display) return 0;
    int s=DefaultScreen(display);
    window=XCreateSimpleWindow(display,RootWindow(display,s),20,20,360,120,1,BlackPixel(display,s),WhitePixel(display,s));
    gc=XCreateGC(display,window,0,NULL);
    wm_delete=XInternAtom(display,"WM_DELETE_WINDOW",False);
    wm_protocols=XInternAtom(display,"WM_PROTOCOLS",False);
    XSetWMProtocols(display,window,&wm_delete,1);
    XStoreName(display,window,"Nexa NDI reference");
    XSelectInput(display,window,ExposureMask|ButtonReleaseMask|StructureNotifyMask);
    return 1;
}
static void draw(void) {
    if (!display || !window || !rooted || !model.present) return;
    XClearWindow(display,window);
    XDrawRectangle(display,window,gc,20,25,318,65);
    /* Xlib core fonts are byte-oriented. This reference supports ASCII labels. */
    char text[64]; size_t n=model.text_len;
    for(size_t i=0;i<n;++i) text[i]=(model.text[i]>=32 && model.text[i]<127)?model.text[i]:'?';
    if (n) XDrawString(display,window,gc,30,62,text,(int)n);
    if (model.disabled) XDrawLine(display,window,gc,20,25,338,90);
    XFlush(display);
}
static void shutdown_display(void) {
    if (display) { if (gc) XFreeGC(display,gc); if (window) XDestroyWindow(display,window); XCloseDisplay(display); }
    display=NULL; window=0; gc=0; rooted=closing=0; memset(&model,0,sizeof(model));
}
NEXA_NDI_EXPORT int32_t nexa_ndi_v1(uint32_t op,const uint8_t *input,size_t len,const uint8_t **output,size_t *out_len) {
    *output=NULL; *out_len=0;
    if (len && !input) return NEXA_NDI_ERROR;
    switch(op) {
    case NEXA_NDI_MANIFEST:
        if(len) return NEXA_NDI_ERROR;
        *output=(const uint8_t*)manifest; *out_len=sizeof(manifest)-1; return NEXA_NDI_OK;
    case NEXA_NDI_APPLY: {
        Model next=model;
        if(!parse(&next,input,len) || (next.present && !init())) return NEXA_NDI_ERROR;
        /* Input events queued against the old renderer state must not be relabelled. */
        if(display && window) { XEvent e; XSync(display,False); while(XCheckWindowEvent(display,window,ButtonReleaseMask,&e)) {} }
        model=next;
        if(!model.present && rooted) { if(window) XUnmapWindow(display,window); rooted=0; }
        draw(); return NEXA_NDI_OK;
    }
    case NEXA_NDI_ROOTS:
        if(len<8 || memcmp(input,model.generation,8)) return NEXA_NDI_ERROR;
        if(len==8 && !model.present) return NEXA_NDI_OK;
        if(len!=24 || !model.present || !zero(input+8,8) || !node_is(&model,input+16) || !window) return NEXA_NDI_ERROR;
        if(!rooted) { rooted=1; XMapWindow(display,window); }
        draw(); return NEXA_NDI_OK;
    case NEXA_NDI_POLL:
        if(len) return NEXA_NDI_ERROR;
        if(!display || closing) return NEXA_NDI_IDLE;
        while(XPending(display)) {
            XEvent e; XNextEvent(display,&e);
            if(e.type==Expose) draw();
            if((e.type==ClientMessage && e.xclient.message_type==wm_protocols && e.xclient.format==32 && (Atom)e.xclient.data.l[0]==wm_delete) || e.type==DestroyNotify) {
                if(e.type==DestroyNotify) window=0;
                closing=1; message[0]=NEXA_NDI_CLOSE; *output=message; *out_len=1; return NEXA_NDI_OK;
            }
            if(e.type==ButtonRelease && e.xbutton.button==Button1 && rooted && model.present && model.listening && !model.disabled && e.xbutton.x>=20 && e.xbutton.x<=338 && e.xbutton.y>=25 && e.xbutton.y<=90) {
                message[0]=NEXA_NDI_EVENT; memcpy(message+1,model.generation,8); memcpy(message+9,model.node,8);
                memset(message+17,0,16); message[17]=30008&255; message[18]=30008>>8;
                *output=message; *out_len=sizeof(message); return NEXA_NDI_OK;
            }
        }
        return NEXA_NDI_IDLE;
    case NEXA_NDI_SHUTDOWN:
        if(len) return NEXA_NDI_ERROR;
        shutdown_display(); return NEXA_NDI_OK;
    default: return NEXA_NDI_ERROR;
    }
}
