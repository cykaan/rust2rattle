# serdesiz.py <crate>: deneme kopyasında serde türetmelerinin açılmış bloklarını siler
import sys,glob,re
n=0
for f in glob.glob(sys.argv[1]+'/src/**/*.rs',recursive=True):
    t=open(f).read(); o=t; i=0
    while True:
        m=re.compile(r'^(?:// rust2rattle: serde türetmesi[^\n]*\n)?(?:[ \t]*#\[doc\(hidden\)\]\n)?(?:[ \t]*#\[allow\([^\]]*?\)\]\n)?[ \t]*const _: \(\) =\s*\{',re.M|re.S).search(t,i)
        if not m: break
        k=m.end()-1; d=0; j=k
        while True:
            c=t[j]
            if c=='"':
                j+=1
                while t[j]!='"': j+=2 if t[j]=='\\' else 1
            elif c=='{': d+=1
            elif c=='}':
                d-=1
                if d==0: break
            j+=1
        j+=1
        if t[j]==';': j+=1
        if '_serde' in t[k:j]: t=t[:m.start()]+t[j:]; i=m.start(); n+=1
        else: i=j
    if t!=o: open(f,'w').write(t)
print(n,'blok')
