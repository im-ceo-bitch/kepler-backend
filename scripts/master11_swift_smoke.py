"""Execute a real Swift client against a loopback workerd with intercepted providers."""
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path
import smoke_native_business_onboarding as smoke
import master11_devices_smoke as devices


def run(client):
    source=(client/'Sources/TripAccess/TripAPI.swift').read_text()
    start='URL(string: "https://iumrah.app/api/business/v1/trip-access/" + path)'
    assert source.count(start)==1
    patched=source.replace(start,'URL(string: ProcessInfo.processInfo.environment["TRIP_TEST_ORIGIN"]! + "/api/business/v1/trip-access/" + path)')
    assert 'https://iumrah.app/api/' not in patched
    with tempfile.TemporaryDirectory() as directory:
        tmp=Path(directory)
        api=tmp/'TripAPI.swift'
        api.write_text(patched)
        binary=tmp/'trip-check'
        subprocess.run(['swiftc','-swift-version','6',api,client/'Tests/TripAccess/TripWorkerChecks.swift','-o',binary],check=True)
        original=devices.invitations
        def exercise(call,path,phone,desktop):
            original(call,path,phone,desktop)
            origin=smoke.http.BASE
            assert re.fullmatch('http://127[.]0[.]0[.]1:[0-9]{1,5}',origin)
            url=call('GET',path+'/connect',headers=phone)['url']
            env=dict(os.environ,TRIP_TEST_ORIGIN=origin,NO_PROXY='127.0.0.1',no_proxy='127.0.0.1')
            subprocess.run([binary],input=url+'\n',text=True,env=env,timeout=40,check=True)
            call('POST','/__test/advance-proof',{})
        devices.invitations=exercise
        try:
            smoke.main()
        finally:
            devices.invitations=original


if __name__=='__main__':
    run(Path(sys.argv[1]).resolve())
