//! The weather for the weather widget, from Open-Meteo (open-meteo.com).
//!
//! That service is free and needs no account. It is asked two things: which places have a name that
//! was typed, and how the weather is at a place's position. Nothing else is sent. Windows' own part
//! for the web fetches the answers, so nothing is added to the app for it.

use serde::{Deserialize, Serialize};
use std::{ffi::c_void, ptr::null_mut, sync::Mutex};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    },
};

/// The place whose weather is shown.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// A place that was found for a typed name: what to call it in a list, and the place itself.
#[derive(Serialize)]
pub struct Found {
    /// The name with its region and country, such as "London, England, United Kingdom".
    pub label: String,
    pub place: Place,
}

/// The weather at the place, as the widget shows it.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Report {
    pub place: String,
    pub temperature: f32,
    pub high: f32,
    pub low: f32,
    /// A few words, such as "Partly cloudy".
    pub words: &'static str,
    /// The kind of sky, and whether it is day there, for a drawn picture of the weather.
    pub sky: Sky,
    pub day: bool,
    pub fahrenheit: bool,
}

/// The kinds of sky that a picture of the weather can show.
#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
pub enum Sky {
    Clear,
    Partly,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Storm,
}

static NOW: Mutex<Option<Report>> = Mutex::new(None);

/// The weather that was fetched last. The widgets look here.
pub fn now() -> Option<Report> {
    NOW.lock().unwrap().clone()
}

pub fn set(report: Option<Report>) {
    *NOW.lock().unwrap() = report;
}

/// The places that have this name, the best matches first.
pub fn find(name: &str) -> Result<Vec<Found>, ()> {
    let asked: String = url::form_urlencoded::byte_serialize(name.trim().as_bytes()).collect();
    let answer = get("geocoding-api.open-meteo.com", &format!("/v1/search?name={asked}&count=6&language=en&format=json")).ok_or(())?;
    found(&answer).ok_or(())
}

/// The weather at a place, now and today's highest and lowest.
pub fn fetch(place: &Place, fahrenheit: bool) -> Result<Report, ()> {
    let unit = if fahrenheit { "&temperature_unit=fahrenheit" } else { "" };
    let asked = format!(
        "/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,weather_code,is_day&daily=temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=1{unit}",
        place.latitude, place.longitude
    );
    let answer = get("api.open-meteo.com", &asked).ok_or(())?;
    report(&answer, place, fahrenheit).ok_or(())
}

/// Reads the service's answer to "which places have this name".
fn found(answer: &str) -> Option<Vec<Found>> {
    let all: serde_json::Value = serde_json::from_str(answer).ok()?;
    // Without any match, the answer has no list at all.
    let places = all.get("results").and_then(|list| list.as_array()).cloned().unwrap_or_default();
    Some(
        places
            .iter()
            .filter_map(|one| {
                let name = one.get("name")?.as_str()?.to_string();
                let mut label = name.clone();
                for part in ["admin1", "country"] {
                    if let Some(more) = one.get(part).and_then(|more| more.as_str()).filter(|more| !more.is_empty() && !label.ends_with(*more)) {
                        label = format!("{label}, {more}");
                    }
                }
                Some(Found { label, place: Place { name, latitude: one.get("latitude")?.as_f64()?, longitude: one.get("longitude")?.as_f64()? } })
            })
            .collect(),
    )
}

/// Reads the service's answer to "how is the weather there".
fn report(answer: &str, place: &Place, fahrenheit: bool) -> Option<Report> {
    let all: serde_json::Value = serde_json::from_str(answer).ok()?;
    let now = all.get("current")?;
    let today = all.get("daily")?;
    let first = |list: &str| today.get(list)?.as_array()?.first()?.as_f64();
    let code = now.get("weather_code")?.as_u64()?;
    let day = now.get("is_day").and_then(|day| day.as_u64()) != Some(0);
    Some(Report {
        place: place.name.clone(),
        temperature: now.get("temperature_2m")?.as_f64()? as f32,
        high: first("temperature_2m_max")? as f32,
        low: first("temperature_2m_min")? as f32,
        words: words(code, day),
        sky: sky(code),
        day,
        fahrenheit,
    })
}

/// The kind of sky for the service's number. What has no picture of its own counts as cloudy.
fn sky(code: u64) -> Sky {
    match code {
        0 | 1 => Sky::Clear,
        2 => Sky::Partly,
        45 | 48 => Sky::Fog,
        51..=67 | 80..=82 => Sky::Rain,
        71..=77 | 85 | 86 => Sky::Snow,
        95..=99 => Sky::Storm,
        _ => Sky::Cloudy,
    }
}

/// The weather in a few words. The service gives a number, by the list that weather stations all over the world use.
fn words(code: u64, day: bool) -> &'static str {
    match code {
        0 if day => "Sunny",
        0 => "Clear",
        1 if day => "Mostly sunny",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Cloudy",
        45 | 48 => "Fog",
        51 | 53 | 55 => "Drizzle",
        56 | 57 => "Freezing drizzle",
        61 => "Light rain",
        63 => "Rain",
        65 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71 => "Light snow",
        73 => "Snow",
        75 => "Heavy snow",
        77 => "Snow grains",
        80 | 81 => "Showers",
        82 => "Heavy showers",
        85 | 86 => "Snow showers",
        95 => "Thunderstorm",
        96 | 99 => "Thunderstorm with hail",
        _ => "",
    }
}

/// Fetches one page from a site, over a safe connection. Nothing when it can't be had within a few seconds.
fn get(site: &str, page: &str) -> Option<String> {
    // SAFETY: every handle that was opened is closed again before this returns.
    unsafe {
        let session = WinHttpOpen(w!("MMWallpaper"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if session.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(session, 8000, 8000, 8000, 10000);
        let connection = WinHttpConnect(session, &HSTRING::from(site), 443, 0);
        let request = if connection.is_null() { null_mut() } else { WinHttpOpenRequest(connection, w!("GET"), &HSTRING::from(page), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE) };
        let mut answer = Vec::new();
        let mut fine = false;
        if !request.is_null() && WinHttpSendRequest(request, None, None, 0, 0, 0).is_ok() && WinHttpReceiveResponse(request, null_mut()).is_ok() {
            let (mut status, mut size) = (0u32, size_of::<u32>() as u32);
            let _ = WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as *mut c_void), &mut size, null_mut());
            fine = status == 200;
            while fine {
                let mut waiting = 0u32;
                if WinHttpQueryDataAvailable(request, &mut waiting).is_err() || waiting == 0 {
                    break;
                }
                let at = answer.len();
                answer.resize(at + waiting as usize, 0);
                let mut read = 0u32;
                fine = WinHttpReadData(request, answer[at..].as_mut_ptr() as *mut c_void, waiting, &mut read).is_ok();
                answer.truncate(at + read as usize);
                // An answer of this kind is a few thousand letters. Much more is something else.
                fine &= answer.len() < 1_000_000;
            }
        }
        for handle in [request, connection, session] {
            if !handle.is_null() {
                let _ = WinHttpCloseHandle(handle);
            }
        }
        if fine { String::from_utf8(answer).ok() } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answers_of_the_service_are_read() {
        let places = r#"{"results":[{"id":2643743,"name":"London","latitude":51.50853,"longitude":-0.12574,"country":"United Kingdom","admin1":"England"},{"name":"Singapore","latitude":1.28967,"longitude":103.85007,"country":"Singapore"}],"generationtime_ms":0.6}"#;
        let found = found(places).unwrap();
        assert_eq!(found[0].label, "London, England, United Kingdom");
        assert_eq!(found[0].place, Place { name: "London".into(), latitude: 51.50853, longitude: -0.12574 });
        assert_eq!(found[1].label, "Singapore");
        assert!(super::found(r#"{"generationtime_ms":0.3}"#).unwrap().is_empty());
        assert!(super::found("not an answer").is_none());

        let weather = r#"{"latitude":51.51,"current":{"time":"2027-01-01T17:15","interval":900,"temperature_2m":2.6,"weather_code":3,"is_day":0},"daily":{"time":["2027-01-01"],"temperature_2m_max":[4.6],"temperature_2m_min":[2.3]}}"#;
        let report = report(weather, &found[0].place, false).unwrap();
        assert_eq!(report, Report { place: "London".into(), temperature: 2.6, high: 4.6, low: 2.3, words: "Cloudy", sky: Sky::Cloudy, day: false, fahrenheit: false });
        assert_eq!([0, 2, 48, 63, 81, 75, 86, 96, 3, 1000].map(sky), [Sky::Clear, Sky::Partly, Sky::Fog, Sky::Rain, Sky::Rain, Sky::Snow, Sky::Snow, Sky::Storm, Sky::Cloudy, Sky::Cloudy]);
        assert!(super::report(r#"{"error":true,"reason":"out of range"}"#, &found[0].place, false).is_none());
        assert_eq!((words(0, true), words(0, false), words(63, true), words(1234, true)), ("Sunny", "Clear", "Rain", ""));
    }
}
