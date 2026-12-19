# Hands the list of sessions to the iPhone's Home and Lock Screen widgets (targets/widget).
Pod::Spec.new do |s|
  s.name           = 'ArakunWidgets'
  s.version        = '1.0.0'
  s.summary        = 'Keeps the list Arakun\'s widgets draw where they read it'
  s.author         = 'Arakun'
  s.license        = 'AGPL-3.0'
  s.homepage       = 'https://github.com/ArakunAI/arakun'
  s.platforms      = { :ios => '17.0' }
  s.swift_version  = '5.9'
  s.source         = { git: '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.frameworks     = 'WidgetKit'
  s.source_files   = '*.swift'
end
