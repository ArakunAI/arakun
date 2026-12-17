# The phone's side of the link to the Apple Watch app (targets/watch).
Pod::Spec.new do |s|
  s.name           = 'ArakunWatch'
  s.version        = '1.0.0'
  s.summary        = 'Moves the watch format between Arakun and its Apple Watch app'
  s.author         = 'Arakun'
  s.license        = 'AGPL-3.0'
  s.homepage       = 'https://github.com/ArakunAI/arakun'
  s.platforms      = { :ios => '17.0' }
  s.swift_version  = '5.9'
  s.source         = { git: '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.frameworks     = 'WatchConnectivity'
  s.source_files   = '*.swift'
end
