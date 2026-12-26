//! ISO 4217 codes and how many decimal places each one's minor unit has. An amount is kept as an
//! integer count of minor units, so a yen is one unit and a dinar of Kuwait is a thousand.

/// The active codes of the ISO 4217 list as published in 2025, funds codes included, metals and
/// test codes left out. Each has two decimals unless named below.
const CODES: &str = "AED AFN ALL AMD ANG AOA ARS AUD AWG AZN BAM BBD BDT BGN BHD BIF BMD BND BOB \
    BOV BRL BSD BTN BWP BYN BZD CAD CDF CHE CHF CHW CLF CLP CNY COP COU CRC CUP CVE CZK DJF DKK \
    DOP DZD EGP ERN ETB EUR FJD FKP GBP GEL GHS GIP GMD GNF GTQ GYD HKD HNL HTG HUF IDR ILS INR \
    IQD IRR ISK JMD JOD JPY KES KGS KHR KMF KPW KRW KWD KYD KZT LAK LBP LKR LRD LSL LYD MAD MDL \
    MGA MKD MMK MNT MOP MRU MUR MVR MWK MXN MXV MYR MZN NAD NGN NIO NOK NPR NZD OMR PAB PEN PGK \
    PHP PKR PLN PYG QAR RON RSD RUB RWF SAR SBD SCR SDG SEK SGD SHP SLE SOS SRD SSP STN SVC SYP \
    SZL THB TJS TMT TND TOP TRY TTD TWD TZS UAH UGX USD USN UYI UYU UYW UZS VED VES VND VUV WST \
    XAF XCD XCG XOF XPF YER ZAR ZMW ZWG";
const NONE: &str = "BIF CLP DJF GNF ISK JPY KMF KRW PYG RWF UGX UYI VND VUV XAF XOF XPF";
const THREE: &str = "BHD IQD JOD KWD LYD OMR TND";
const FOUR: &str = "CLF UYW";

/// The decimal places of `code`'s minor unit, or `None` for what is not a code on the list.
pub fn decimals(code: &str) -> Option<u32> {
    let listed = |list: &str| code.len() == 3 && list.split_whitespace().any(|c| c == code);
    if !listed(CODES) {
        return None;
    }
    Some(if listed(NONE) {
        0
    } else if listed(THREE) {
        3
    } else if listed(FOUR) {
        4
    } else {
        2
    })
}
