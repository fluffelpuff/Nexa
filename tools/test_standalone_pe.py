"""PE template checks and Windows cross-build ordering."""
import shutil
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
import build_distribution as build


def fixture(target: int, machine: int, fingerprint: bytes) -> bytes:
    data = bytearray(1536)
    data[:2] = b'MZ'
    struct.pack_into('<I',data,60,64)
    data[64:68] = b'PE\0\0'
    struct.pack_into('<HHIIIHH',data,68,machine,2,0,0,0,112,2)
    struct.pack_into('<H',data,88,0x20b)
    for field,value in [(8,1024),(32,4096),(36,512),(56,12288),(60,512)]:
        struct.pack_into('<I',data,88+field,value)
    for p,name,size,va,raw in [(200,b'.nxhdr',120,4096,512),(240,b'.nxpay',1,8192,1024)]:
        struct.pack_into('<8sIIIIIIHHI',data,p,name,size,va,512,raw,0,0,0,0,0x40000040)
    data[512:632] = b'NXPAY001'+struct.pack('<IIQ',1,target,0)+bytes(32)+fingerprint
    return bytes(data)


class StandalonePeTests(unittest.TestCase):
    def test_validate_rejects_bad_templates(self):
        digest = b'1'*64
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)/'template.exe'
            data = fixture(9,0x8664,digest)
            path.write_bytes(data)
            build.validate_pe_template(path,9,0x8664,digest)
            for target,machine,fingerprint in [(10,0x8664,digest),(9,0xaa64,digest),(9,0x8664,b'2'*64)]:
                with self.assertRaises(ValueError):
                    build.validate_pe_template(path,target,machine,fingerprint)
            for invalid in [data[:63],data[:1200],data[:280]+b'1'+data[281:],data[:1024]+b'1'+data[1025:]]:
                path.write_bytes(invalid)
                with self.assertRaises(ValueError):
                    build.validate_pe_template(path,9,0x8664,digest)

    def test_cross_build_both_pe_templates_before_final_compiler(self):
        calls = []
        with tempfile.TemporaryDirectory() as directory:
            dest = Path(directory)
            def run(args,env):
                calls.append((args,env.copy()))
                if 'payload-cli' in args:
                    triple = args[args.index('--target')+1]
                    _,_,target,machine = next(t for t in build.PE_TARGETS if t[1] == triple)
                    path = dest/'payload-build'/triple/'release'/'nxvm.exe'
                    path.parent.mkdir(parents=True,exist_ok=True)
                    path.write_bytes(fixture(target,machine,(build.ROOT/'ABI-FINGERPRINT').read_bytes().strip()))
            with patch.object(build,'TARGET',dest), patch.object(build,'run',side_effect=run):
                build.build('standalone-pe')
            cargo = [(args,env) for args,env in calls if args[:2] == ['cargo','build']]
            self.assertEqual(len(cargo),5)
            for (args,env),(name,triple,_,_) in zip(cargo[1:3],build.PE_TARGETS):
                self.assertIn(triple,args)
                self.assertIn('payload-cli',args)
                self.assertNotIn('NEXA_PAYLOAD_TEMPLATES',env)
                self.assertTrue((dest/'payload-templates-pe'/name).is_file())
            self.assertIn('nexa-compiler',cargo[3][0])
            self.assertEqual(cargo[3][1]['NEXA_PAYLOAD_FORMAT'],'pe')
            self.assertEqual(cargo[3][1]['NEXA_PAYLOAD_TEMPLATES'],str(dest/'payload-templates-pe'))
            self.assertNotIn('payload-cli',cargo[4][0])

    @unittest.skipUnless(shutil.which('clang') and shutil.which('lld-link'),'Windows cross-linker unavailable')
    def test_real_pe_templates_for_both_machines(self):
        fingerprint = (build.ROOT/'ABI-FINGERPRINT').read_bytes().strip()
        for _,triple,target,machine in build.PE_TARGETS:
            with tempfile.TemporaryDirectory() as directory:
                path = Path(directory)
                data = b'NXPAY001'+struct.pack('<IIQ',1,target,0)+bytes(32)+fingerprint
                source = path/'template.c'
                source.write_text('#pragma section(".nxhdr",read)\n#pragma section(".nxpay",read)\n'
                    '__declspec(allocate(".nxhdr")) const unsigned char h[120] = {'+','.join(map(str,data))+'};\n'
                    '__declspec(allocate(".nxpay")) const unsigned char p[1]={0};\n'
                    'int main(void){return *(volatile const unsigned char*)h+*(volatile const unsigned char*)p;}\n')
                obj = path/'template.obj'
                exe = path/'template.exe'
                subprocess.run(['clang','--target='+triple,'-c',str(source),'-o',str(obj)],check=True)
                subprocess.run(['lld-link','/entry:main','/subsystem:console','/nodefaultlib','/filealign:4096','/out:'+str(exe),str(obj)],check=True)
                build.validate_pe_template(exe,target,machine,fingerprint)


if __name__ == '__main__':
    unittest.main()
