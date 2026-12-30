// Image-only PDF generation. The API accepts JPEG pages, never arbitrary PDF bytes.
// No scripting, forms, annotations, links, attachments or external resources.
pub const MAX_PDF:usize=1_250_000;
pub const MAX_PAGE:usize=360_000;
const B64:&[u8;64]=b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn encode(data:&[u8])->String{
 let mut s=String::with_capacity((data.len()+2)/3*4);
 for c in data.chunks(3){let n=(u32::from(c[0])<<16)|(u32::from(*c.get(1).unwrap_or(&0))<<8)|u32::from(*c.get(2).unwrap_or(&0));
 s.push(B64[(n>>18) as usize] as char);s.push(B64[((n>>12)&63) as usize] as char);
 s.push(if c.len()>1{B64[((n>>6)&63) as usize] as char}else{'='});s.push(if c.len()>2{B64[(n&63) as usize] as char}else{'='});}
 s
}
pub fn decode(data:&str,max:usize)->Option<Vec<u8>>{
 if data.is_empty()||data.len()%4!=0||data.len()>((max+2)/3)*4{return None;}
 let val=|b:u8|match b{b'A'..=b'Z'=>Some(b-b'A'),b'a'..=b'z'=>Some(b-b'a'+26),b'0'..=b'9'=>Some(b-b'0'+52),b'+'=>Some(62),b'/'=>Some(63),_=>None};
 let mut out=Vec::with_capacity(data.len()/4*3);
 let chunks=data.as_bytes().chunks_exact(4);let count=chunks.len();
 for (i,c) in chunks.enumerate(){let a=val(c[0])?;let b=val(c[1])?;out.push((a<<2)|(b>>4));
 if c[2]==b'='{if i+1!=count||c[3]!=b'='||b&15!=0{return None;}}
 else{let x=val(c[2])?;out.push((b<<4)|(x>>2));if c[3]==b'='{if i+1!=count||x&3!=0{return None;}}else{out.push((x<<6)|val(c[3])?);}}}
 if out.len()>max{return None;}Some(out)
}
fn dimensions(j:&[u8])->Option<(u16,u16,u8)>{
 if j.len()<16||j.len()>MAX_PAGE||!j.starts_with(&[0xff,0xd8])||!j.ends_with(&[0xff,0xd9]){return None;}
 let mut i=2;
 while i+4<=j.len(){if j[i]!=0xff{return None;}while j.get(i)==Some(&0xff){i+=1;}let marker=*j.get(i)?;i+=1;
 if matches!(marker,0xd9|0xda|0x00|0xd8){return None;}let len=usize::from(u16::from_be_bytes([*j.get(i)?,*j.get(i+1)?]));
 if len<2||i.checked_add(len)? > j.len(){return None;}
 if matches!(marker,0xc0|0xc1|0xc2){
 if len<8||j[i+2]!=8{return None;}let h=u16::from_be_bytes([j[i+3],j[i+4]]);let w=u16::from_be_bytes([j[i+5],j[i+6]]);let c=j[i+7];
 return ((200..=3200).contains(&w)&&(200..=3200).contains(&h)&&matches!(c,1|3)&&len==8+3*usize::from(c)).then_some((w,h,c));}
 i+=len;
 }None
}
pub fn build(pages:&[Vec<u8>])->Option<Vec<u8>>{
 if !(1..=4).contains(&pages.len()){return None;}
 let mut objects:Vec<Vec<u8>>=vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),Vec::new()];
 let mut kids=Vec::new();
 for page in pages{let(w,h,c)=dimensions(page)?;let p=objects.len()+1;let im=p+1;let content=p+2;
 let (pw,ph) = if w>=h{(842.,595.)}else{(595.,842.)};let scale:f64=f64::min((pw-24.)/f64::from(w),(ph-24.)/f64::from(h));
 let (dw,dh)=(f64::from(w)*scale,f64::from(h)*scale);
 let cmd=format!("q {:.3} 0 0 {:.3} {:.3} {:.3} cm /Scan Do Q\n",dw,dh,(pw-dw)/2.,(ph-dh)/2.);
 objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Resources << /XObject << /Scan {im} 0 R >> >> /Contents {content} 0 R >>").into_bytes());
 let colors=if c==1{"DeviceGray"}else{"DeviceRGB"};
 let mut stream=format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /{colors} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",page.len()).into_bytes();
 stream.extend_from_slice(page);stream.extend_from_slice(b"\nendstream");objects.push(stream);
 objects.push(format!("<< /Length {} >>\nstream\n{}endstream",cmd.len(),cmd).into_bytes());kids.push(format!("{p} 0 R"));}
 objects[1]=format!("<< /Type /Pages /Count {} /Kids [{}] >>",pages.len(),kids.join(" ")).into_bytes();
 let mut pdf=b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();let mut offsets=vec![0usize];
 for (i,obj) in objects.iter().enumerate(){offsets.push(pdf.len());pdf.extend_from_slice(format!("{} 0 obj\n",i+1).as_bytes());pdf.extend_from_slice(obj);pdf.extend_from_slice(b"\nendobj\n");}
 let xref=pdf.len();pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n",offsets.len()).as_bytes());
 for o in offsets.iter().skip(1){pdf.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());}
 pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",offsets.len()).as_bytes());
 (pdf.len()<=MAX_PDF).then_some(pdf)
}
#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn base64_is_canonical_and_bounded(){for data in [b"a".as_slice(),b"ab",b"abc",b"abcd"]{assert_eq!(decode(&encode(data),data.len()).unwrap(),data);}assert!(decode("YR==",10).is_none());assert!(decode("AAAA",2).is_none());assert!(decode("YQ==AAAA",9).is_none());}
 #[test]fn rejects_non_jpeg_and_excess_pages(){assert!(build(&[b"%PDF-1.4".to_vec()]).is_none());assert!(build(&[]).is_none());assert!(build(&[vec![0;10],vec![0;10],vec![0;10],vec![0;10],vec![0;10]]).is_none());}
}
