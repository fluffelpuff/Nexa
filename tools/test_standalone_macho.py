"""Mach-O payload template validation and cross-build integration."""
import struct
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
import build_distribution as build
from test_standalone import fixture as elf_fixture
from test_standalone_pe import fixture as pe_fixture


def fixture(target, machine, fingerprint):
    page = 16384 if machine == 12 else 4096
    base = 0x100000000
    b = bytearray(2*page+32)
    struct.pack_into('<IIIIIIII', b, 0, 0xfeedfacf, 0x01000000 | machine, 0, 2, 4, 0, 0, 0)
    p = 32
    for name,vm,vs,off,fs,entries in [
        (b'__TEXT',base,page,0,page,[(b'__text',1024,16,0)]),
        (b'__DATA',base+page,2*page,page,page,[(b'__nxhdr',0,120,0),(b'__nxpay',120,1,0),(b'__bss',page,page,1)]),
        (b'__LINKEDIT',base+3*page,page,2*page,32,[])]:
        size = 72+80*len(entries)
        prot = 5 if name == b'__TEXT' else 3 if name == b'__DATA' else 1
        struct.pack_into('<II16sQQQQIIII',b,p,0x19,size,name,vm,vs,off,fs,prot,prot,len(entries),0)
        for i,(section,relative,length,flags) in enumerate(entries):
            struct.pack_into('<16s16sQQIIIIIIII',b,p+72+80*i,section,name,vm+relative,length,0 if flags else off+relative,0,0,0,flags,0,0,0)
        p += size
    struct.pack_into('<IIIIII',b,p,2,24,2*page,1,2*page+16,16)
    struct.pack_into('<I',b,20,p+24-32)
    b[page:page+120] = b'NXPAY001'+struct.pack('<IIQ',1,target,0)+bytes(32)+fingerprint
    return bytes(b)


class StandaloneMachOTests(unittest.TestCase):
    def test_validate_both_machines_and_reject_invalid(self):
        digest = b'1'*64
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)/'template'
            for _,_,target,machine in build.MACHO_TARGETS:
                data = fixture(target,machine,digest)
                path.write_bytes(data)
                build.validate_macho_template(path,target,machine,digest)
                for invalid in [data[:31],data[:-1],data[:12]+b'\x01'+data[13:],data[:600]+b'\x01'+data[601:]]:
                    path.write_bytes(invalid)
                    with self.assertRaises(ValueError):
                        build.validate_macho_template(path,target,machine,digest)
                path.write_bytes(data)
                for wrong in [(target+1,machine,digest),(target,7 if machine==12 else 12,digest),(target,machine,b'2'*64)]:
                    with self.assertRaises(ValueError):
                        build.validate_macho_template(path,*wrong)

    def test_selected_foreign_features_for_all_template_formats(self):
        selected = ('scriptrun-python', 'vmrun-java')
        targets = build.ELF_TARGETS + build.PE_TARGETS + build.MACHO_TARGETS
        calls = []
        with tempfile.TemporaryDirectory() as directory:
            dest = Path(directory)
            def run(args, env):
                calls.append(args)
                if 'payload-cli' not in args:
                    return
                self.assertIn(','.join(selected), args)
                triple = args[args.index('--target')+1]
                _,_,target,machine = next(t for t in targets if t[1]==triple)
                windows = triple.endswith('msvc')
                macho = triple.endswith('darwin')
                f = pe_fixture if windows else fixture if macho else elf_fixture
                digest = (build.ROOT/'ABI-FINGERPRINT').read_bytes().strip()
                data = bytearray(f(target,machine,digest))
                pos = data.index(b'NXPAY001')
                data[pos+9] = build.foreign_mask(selected)
                path = dest/'payload-build'/triple/'release'/('nxvm.exe' if windows else 'nxvm')
                path.parent.mkdir(parents=True,exist_ok=True)
                path.write_bytes(data)
                validator = build.validate_pe_template if windows else build.validate_macho_template if macho else build.validate_elf_template
                with self.assertRaises(ValueError):
                    validator(path,target,machine,digest)  # mismatched profile
            with patch.object(build,'TARGET',dest),patch.object(build,'run',side_effect=run):
                build.build('standalone-all', selected)
            self.assertEqual(sum('payload-cli' in args for args in calls), len(targets))
            for args in [args for args in calls if args[:2]==['cargo','build']][-2:]:
                self.assertIn(','.join(selected),args)

    def test_macho_and_all_templates_built_before_compiler(self):
        for mode, targets, resource, format_name in [
            ('standalone-macho',build.MACHO_TARGETS,'payload-templates-macho','macho'),
            ('standalone-all',build.ELF_TARGETS+build.PE_TARGETS+build.MACHO_TARGETS,'payload-templates-all','all')]:
            calls = []
            with tempfile.TemporaryDirectory() as directory:
                dest = Path(directory)
                def run(args,env):
                    calls.append((args,env.copy()))
                    if 'payload-cli' in args:
                        triple = args[args.index('--target')+1]
                        _,_,target,machine = next(t for t in targets if t[1]==triple)
                        windows = triple.endswith('msvc')
                        f = pe_fixture if windows else fixture if triple.endswith('darwin') else elf_fixture
                        path = dest/'payload-build'/triple/'release'/('nxvm.exe' if windows else 'nxvm')
                        path.parent.mkdir(parents=True,exist_ok=True)
                        path.write_bytes(f(target,machine,(build.ROOT/'ABI-FINGERPRINT').read_bytes().strip()))
                with patch.object(build,'TARGET',dest),patch.object(build,'run',side_effect=run):
                    build.build(mode)
                cargo = [(args,env) for args,env in calls if args[:2] in (['cargo','build'],['cargo','rustc'])]
                self.assertEqual(len(cargo),len(targets)+3)
                for (args,env),(name,triple,_,_) in zip(cargo[1:-2],targets):
                    self.assertIn(triple,args)
                    self.assertIn('payload-cli',args)
                    self.assertNotIn('NEXA_PAYLOAD_TEMPLATES',env)
                    self.assertTrue((dest/resource/name).is_file())
                    if triple.endswith('darwin'):
                        self.assertIn('link-arg=-Wl,-headerpad,0x100',args)
                        self.assertIn('link-arg=-Wl,-no_adhoc_codesign',args)
                self.assertIn('nexa-compiler',cargo[-2][0])
                self.assertEqual(cargo[-2][1]['NEXA_PAYLOAD_FORMAT'],format_name)
                self.assertEqual(cargo[-2][1]['NEXA_PAYLOAD_TEMPLATES'],str(dest/resource))
                self.assertNotIn('payload-cli',cargo[-1][0])


if __name__ == '__main__':
    unittest.main()
