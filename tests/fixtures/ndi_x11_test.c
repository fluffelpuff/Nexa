/* Exercise the actual X11 renderer through the public NDI ABI, without a VM. */
#include "nexa/ndi.h"
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <assert.h>
#include <string.h>
#include <stdlib.h>

static const uint8_t *out;
static size_t size;
static uint8_t packet[256];
static size_t n;
static void b(unsigned x) { assert(n<sizeof(packet)); packet[n++]=(uint8_t)x; }
static void le(unsigned x,unsigned count) { while(count--) { b(x); x >>= 8; } }
static void batch(unsigned generation,unsigned count) { n=0; le(generation,8); le(count,8); }
static void node(unsigned tag) { b(tag); le(7,8); }
static void text(const char *s) { node(2); le(30006,16); b(3); b(0x0b); b((unsigned)strlen(s)); while(*s) b((unsigned char)*s++); }
static void disabled(unsigned value) { node(2); le(30007,16); b(2); b(value); }
static void apply(void) { assert(nexa_ndi_v1(NEXA_NDI_APPLY,packet,n,&out,&size)==0 && !size); }
static void roots(unsigned generation,int present) { n=0; le(generation,8); if(present) { le(0,8); le(7,8); } assert(nexa_ndi_v1(NEXA_NDI_ROOTS,packet,n,&out,&size)==0 && !size); }
static int poll(void) { return nexa_ndi_v1(NEXA_NDI_POLL,NULL,0,&out,&size); }
static Window find_window(Display *d) {
    Window root,parent,*children=NULL; unsigned count=0; Window found=0;
    assert(XQueryTree(d,DefaultRootWindow(d),&root,&parent,&children,&count));
    for(unsigned i=0;i<count;++i) {
        char *name=NULL;
        if(XFetchName(d,children[i],&name) && name && !strcmp(name,"Nexa NDI reference")) found=children[i];
        if(name) XFree(name);
    }
    if(children) XFree(children);
    return found;
}
static void click(Display *d,Window w) {
    XEvent e; memset(&e,0,sizeof(e)); e.xbutton.type=ButtonRelease; e.xbutton.display=d; e.xbutton.window=w;
    e.xbutton.root=DefaultRootWindow(d); e.xbutton.button=Button1; e.xbutton.x=40; e.xbutton.y=50; e.xbutton.same_screen=True;
    assert(XSendEvent(d,w,False,ButtonReleaseMask,&e)); XSync(d,False);
}
static unsigned long image_hash(Display *d,Window w) {
    XImage *image=XGetImage(d,w,20,25,319,66,AllPlanes,ZPixmap); assert(image);
    unsigned long hash=0; for(int y=0;y<66;++y) for(int x=0;x<319;++x) hash=hash*31+XGetPixel(image,x,y);
    XDestroyImage(image); return hash;
}
int main(void) {
    assert(nexa_ndi_v1(NEXA_NDI_MANIFEST,NULL,0,&out,&size)==0 && size);
    batch(1,3); node(1); le(30005,16); for(int i=0;i<8;++i) b(0xff); le(0,17); text("before"); node(3); le(30008,16); apply(); roots(1,1);
    Display *d=XOpenDisplay(NULL); assert(d); Window w=find_window(d); assert(w);
    assert(poll()==NEXA_NDI_IDLE); XSync(d,False);
    unsigned long before=image_hash(d,w);
    click(d,w); assert(poll()==0 && size==33 && out[0]==NEXA_NDI_EVENT && out[1]==1 && out[9]==7 && out[17]==(30008&255) && out[18]==(30008>>8));
    batch(2,1); text("after"); apply(); roots(2,1); assert(poll()==NEXA_NDI_IDLE); XSync(d,False);
    assert(image_hash(d,w)!=before);
    click(d,w); batch(3,1); disabled(1); apply(); roots(3,1); assert(poll()==NEXA_NDI_IDLE);
    click(d,w); assert(poll()==NEXA_NDI_IDLE);
    batch(4,2); disabled(0); b(99); assert(nexa_ndi_v1(NEXA_NDI_APPLY,packet,n,&out,&size)==NEXA_NDI_ERROR);
    click(d,w); assert(poll()==NEXA_NDI_IDLE); /* rejected batch did not enable the button */
    batch(4,1); disabled(0); apply(); roots(4,1); click(d,w); assert(poll()==0 && out[1]==4);
    XEvent e; memset(&e,0,sizeof(e)); e.xclient.type=ClientMessage; e.xclient.window=w; e.xclient.message_type=XInternAtom(d,"WM_PROTOCOLS",False); e.xclient.format=32; e.xclient.data.l[0]=(long)XInternAtom(d,"WM_DELETE_WINDOW",False);
    assert(XSendEvent(d,w,False,NoEventMask,&e)); XSync(d,False); assert(poll()==0 && size==1 && out[0]==NEXA_NDI_CLOSE);
    batch(5,1); b(0); apply(); roots(5,0);
    assert(nexa_ndi_v1(NEXA_NDI_SHUTDOWN,NULL,0,&out,&size)==0);
    XSync(d,False); assert(!find_window(d)); XCloseDisplay(d); return 0;
}
