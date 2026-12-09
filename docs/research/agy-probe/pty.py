import re,sys,collections
b=open(sys.argv[1],'rb').read()
c=collections.Counter()
for m in re.finditer(rb'\x1b\[\?([0-9;]+)([hl])',b): c['DEC ?'+m.group(1).decode()+m.group(2).decode()]+=1
for m in re.finditer(rb'\x1b\]([0-9]+);([^\x07\x1b]{0,80})',b): c['OSC '+m.group(1).decode()+' '+m.group(2).decode(errors='replace')[:60]]+=1
for m in re.finditer(rb'\x1b\[([>=<?]?[0-9;]*)([cnqtu])',b): c['CSI '+m.group(1).decode()+m.group(2).decode()]+=1
for m in re.finditer(rb'\x1bP([^\x1b]{0,40})',b): c['DCS '+m.group(1).decode(errors='replace')]+=1
# BEL not terminating an OSC
nb=len(re.findall(rb'\x07',re.sub(rb'\x1b\][^\x07\x1b]*\x07',b'',b)))
c['bare BEL']=nb
for k,v in sorted(c.items()): print(v,k)
