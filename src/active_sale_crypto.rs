// AES-256-GCM over the exact tenant, sale, field and traveler slot. No plaintext storage.
use wasm_bindgen::{JsValue,JsCast};
use wasm_bindgen_futures::JsFuture;
use js_sys::{Uint8Array,Reflect,Array,Function};
use worker::Env;
fn s(v:&str)->JsValue{JsValue::from_str(v)}
fn prop(o:&JsValue,k:&str)->Option<JsValue>{Reflect::get(o,&s(k)).ok()}
fn invoke(o:&JsValue,k:&str,args:&[JsValue])->Option<JsValue>{
 let f=prop(o,k)?.dyn_into::<Function>().ok()?;let a=Array::new();for v in args{a.push(v);} f.apply(o,&a).ok()
}
async fn call(o:&JsValue,k:&str,args:&[JsValue])->Option<JsValue>{
 JsFuture::from(invoke(o,k,args)?.dyn_into::<js_sys::Promise>().ok()?).await.ok()
}
fn hex(v:&[u8])->String{v.iter().map(|b|format!("{b:02x}")).collect()}
fn bytes(v:&str)->Option<Vec<u8>>{if v.len()%2!=0||!v.bytes().all(|b|b.is_ascii_hexdigit()){return None;} (0..v.len()).step_by(2).map(|i|u8::from_str_radix(&v[i..i+2],16).ok()).collect()}
pub fn uuid()->Option<String>{
 let c=prop(&js_sys::global().into(),"crypto")?;
 let a=Uint8Array::new_with_length(16);invoke(&c,"getRandomValues",&[a.clone().into()])?;
 let mut b=a.to_vec();b[6]=(b[6]&15)|64;b[8]=(b[8]&63)|128;let h=hex(&b);
 Some(format!("{}-{}-{}-{}-{}",&h[..8],&h[8..12],&h[12..16],&h[16..20],&h[20..]))
}
async fn crypt(env:&Env,aad:&str,nonce:&[u8],input:&[u8],encrypt:bool)->Option<Vec<u8>>{
 let cfg=env.secret("KEPLER_ACTIVE_SALE_DOC_KEY").ok()?.to_string();
 let key=bytes(&cfg)?;if key.len()!=32{return None;}
 gcm(&key,aad,nonce,input,encrypt).await
}
pub(crate) async fn gcm(key:&[u8],aad:&str,nonce:&[u8],input:&[u8],encrypt:bool)->Option<Vec<u8>>{
 if key.len()!=32||nonce.len()!=12{return None;}
 let c=prop(&js_sys::global().into(),"crypto")?;let subtle=prop(&c,"subtle")?;
 let usage=Array::new();let op=if encrypt{"encrypt"}else{"decrypt"};usage.push(&s(op));
 let key=call(&subtle,"importKey",&[s("raw"),Uint8Array::from(key).into(),s("AES-GCM"),JsValue::FALSE,usage.into()]).await?;
 let params:JsValue=js_sys::Object::new().into();
 Reflect::set(&params,&s("name"),&s("AES-GCM")).ok()?;
 Reflect::set(&params,&s("iv"),&Uint8Array::from(nonce).into()).ok()?;
 Reflect::set(&params,&s("additionalData"),&Uint8Array::from(aad.as_bytes()).into()).ok()?;
 let output=call(&subtle,op,&[params,key,Uint8Array::from(input).into()]).await?;
 Some(Uint8Array::new(&output).to_vec())
}
pub async fn seal(env:&Env,aad:&str,value:&str)->Option<String>{
 let c=prop(&js_sys::global().into(),"crypto")?;let a=Uint8Array::new_with_length(12);
 invoke(&c,"getRandomValues",&[a.clone().into()])?;let nonce=a.to_vec();
 let enc=crypt(env,aad,&nonce,value.as_bytes(),true).await?;
 Some(format!("v1:{}:{}",hex(&nonce),hex(&enc)))
}
pub async fn open(env:&Env,aad:&str,value:&str)->Option<String>{
 let (n,c)=value.strip_prefix("v1:")?.split_once(':')?;let n=bytes(n)?;if n.len()!=12{return None;}
 String::from_utf8(crypt(env,aad,&n,&bytes(c)?,false).await?).ok()
}
pub fn jpeg(v:&str)->bool{
 if !(16..=340000).contains(&v.len()) || !v.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'+'|b'/'|b'=')){return false;}
 let Some(raw)=invoke(&js_sys::global().into(),"atob",&[s(v)]) else{return false};
 let Some(raw)=raw.as_string()else{return false};let mut c=raw.chars();
 c.next()==Some('\u{ff}')&&c.next()==Some('\u{d8}')&&c.next()==Some('\u{ff}')&&raw.ends_with("\u{ff}\u{d9}")
}

pub async fn seal_pdf(env:&Env,aad:&str,data:&[u8])->Option<String>{
 let c=prop(&js_sys::global().into(),"crypto")?;let a=Uint8Array::new_with_length(12);
 invoke(&c,"getRandomValues",&[a.clone().into()])?;let nonce=a.to_vec();
 let enc=crypt(env,aad,&nonce,data,true).await?;
 Some(format!("v2:{}:{}",hex(&nonce),crate::active_sale_pdf::encode(&enc)))
}
pub async fn open_pdf(env:&Env,aad:&str,value:&str)->Option<Vec<u8>>{
 let(n,c)=value.strip_prefix("v2:")?.split_once(':')?;let n=bytes(n)?;if n.len()!=12{return None;}
 let enc=crate::active_sale_pdf::decode(c,crate::active_sale_pdf::MAX_PDF+16)?;
 let output=crypt(env,aad,&n,&enc,false).await?; (output.len()<=crate::active_sale_pdf::MAX_PDF).then_some(output)
}
